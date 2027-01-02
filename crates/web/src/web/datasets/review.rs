//! Render reviews and Apply results of dataset changes from the plan service.

use super::sharing::{self, Planned};
use crate::messages::{Kind, problem};
use crate::preview::{self, Preview, Refusal, Work};
use crate::view::{Outcome, Step};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier};
use crate::workflow::{self, Problem, datasets as flow, plans::Taken, sharing as follow};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};
use zino_core::change::{Job, Passphrase, in_subtree};
use zino_core::format::rfc3339;
use zino_core::query::Runner;
use zino_core::reason::Reason;
use zino_helper::{Grant, Payload};

/// Add the pool checks and the text of the review to a plan.
pub(in crate::web) async fn prepare(
    runner: &impl Runner,
    planned: Result<Work, Refusal>,
) -> Result<(Work, Preview), Refusal> {
    let work = planned?;
    let preview = preview::change(runner, &work).await?;
    Ok((work, preview))
}

/// The review page of a prepared plan, before it has an ID.
pub(in crate::web) fn reviewed(work: &Work, preview: Preview) -> Outcome {
    let mut outcome = Outcome::dataset(work.dataset(), preview.heading);
    outcome.state_title = preview.state_title;
    outcome.state = preview.state;
    outcome.message = Some(preview.message);
    outcome.warning = preview.warning;
    outcome.command = preview.command;
    outcome.confirm = work.confirm();
    outcome.passphrase = work.passphrase();
    outcome.repeat_passphrase = work.repeat_passphrase();
    outcome.edit = super::forms::edit(work);
    outcome
}

/// The page of a plan at Apply. A refusal can lead back to the form it came from.
pub(in crate::web) fn applying(work: &Work) -> Outcome {
    let mut outcome = Outcome::dataset(work.dataset(), work.label());
    outcome.step = Some(Step::Result);
    outcome.edit = super::forms::edit(work);
    outcome
}

/// The same with everything that the form had.
fn applying_all(pending: &flow::Pending) -> Outcome {
    let mut outcome = applying(&pending.work);
    if let Some((_, wishes)) = &pending.further {
        sharing::keep(wishes, &mut outcome);
    }
    outcome
}

/// The result page of an applied plan.
pub(in crate::web) fn done(mut outcome: Outcome, work: &Work, message: String) -> Outcome {
    outcome.heading = match work {
        Work::Files(_) | Work::Property(_, Some(_)) => format!("Started: {}", work.label()),
        _ => format!("Done: {}", work.label()),
    };
    outcome.message = Some(message);
    outcome.edit = None;
    outcome.created = match work {
        Work::Create { plan, .. } => Some(plan.name.clone()),
        Work::Clone(plan) => Some(plan.name.clone()),
        _ => None,
    };
    outcome
}

/// Check access and size, store the plan and show it, with `notice` as the problem if given.
pub(super) async fn review<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    dataset: &str,
    planned: Result<Work, Refusal>,
    notice: Option<Problem>,
) -> Response {
    review_granted(app, session, dataset, planned, notice, None).await
}

pub(super) async fn review_granted<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    dataset: &str,
    planned: Result<Work, Refusal>,
    notice: Option<Problem>,
    grant: Option<Grant>,
) -> Response {
    match prepare(&app.runner, planned).await {
        Ok(prepared) => present(app, session, dataset, prepared, notice, grant, None).await,
        Err(refusal) => {
            let outcome = Outcome::dataset(dataset, refusal.heading.clone());
            let problem = Problem::Planning(refusal);
            app.refuse(&session.visit, outcome, &problem, Kind::Dataset, dataset)
                .await
        }
    }
}

pub(super) async fn present<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    dataset: &str,
    (work, preview): (Work, Preview),
    notice: Option<Problem>,
    grant: Option<Grant>,
    further: Option<Planned>,
) -> Response {
    let mut outcome = reviewed(&work, preview);
    if let Some(further) = &further {
        further.describe(app, session, &mut outcome).await;
    }
    let kind = work.kind();
    let grant = match grant {
        Some(grant) => grant,
        None => match app
            .granted(&session.visit, dataset, outcome.heading.clone())
            .await
        {
            Ok(grant) => grant,
            Err(page) => return page,
        },
    };
    let further = further.map(|planned| (planned.further, planned.wishes));
    match flow::store(
        &app.changes,
        &session.token,
        session.visit.name(),
        work,
        grant,
        further,
    ) {
        Ok(plan) => outcome.plan = Some(plan),
        Err(problem) => {
            return app
                .refuse(&session.visit, outcome, &problem, kind, dataset)
                .await;
        }
    }
    if let Some(notice) = notice {
        outcome.notice(&notice, kind, dataset, app.start());
    }
    app.outcome(&session.visit, StatusCode::OK, outcome).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct ApplyForm {
    pub(in crate::web) plan: String,
    /// The typed target name, only for irreversible plans.
    #[serde(default)]
    pub(in crate::web) confirm: String,
    /// Wiped when the form is dropped.
    pub(in crate::web) passphrase: Option<Passphrase>,
    pub(in crate::web) repeat_passphrase: Option<Passphrase>,
}

pub(in crate::web) async fn apply<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<ApplyForm>,
) -> Response {
    crate::web::detached(run(app, session, form)).await
}

async fn run<R: Runner, V: Verifier>(
    app: Arc<App<R, V>>,
    session: WriteSession,
    form: ApplyForm,
) -> Response {
    let (socket, visit) = (&session.socket, &session.visit);
    let pending = match app.changes.take(&form.plan, &session.token, &form.confirm) {
        Taken::Ready(pending) => pending,
        Taken::Expired(pending) => {
            let work = &pending.work;
            let outcome = applying_all(&pending);
            return app
                .refuse(
                    visit,
                    outcome,
                    &Problem::Expired,
                    work.kind(),
                    work.dataset(),
                )
                .await;
        }
        // The typed text is not shown again; a fresh review asks for it anew.
        Taken::Unconfirmed(pending) => {
            let dataset = pending.work.dataset().to_owned();
            let grant = match app.granted(visit, &dataset, pending.work.label()).await {
                Ok(grant) => grant,
                Err(page) => return page,
            };
            let planned = flow::replan(&app.runner, socket, &pending.work, &grant).await;
            let notice = Some(Problem::Unconfirmed);
            return review_granted(&app, &session, &dataset, planned, notice, Some(grant)).await;
        }
        Taken::Missing => {
            let outcome = Outcome::pool("", "Plan not available");
            return app
                .refuse(visit, outcome, &Problem::Missing, Kind::Dataset, "")
                .await;
        }
    };
    let work = &pending.work;
    let dataset = work.dataset().to_owned();
    let mut outcome = applying_all(&pending);
    if pending.further.as_ref().is_some_and(|(_, w)| w.shares())
        && let Err(waiting) = follow::waiting(&app.draft)
    {
        let problem = Problem::Changed(Some(waiting));
        return app
            .refuse(visit, outcome, &problem, work.kind(), &dataset)
            .await;
    }
    let passphrase = match flow::passphrase(work, form.passphrase, form.repeat_passphrase) {
        Ok(passphrase) => passphrase,
        Err(wrong) => {
            let problem = Problem::Passphrase(wrong);
            return app
                .refuse(visit, outcome, &problem, work.kind(), &dataset)
                .await;
        }
    };
    // A job reports itself; only a change that ends with this request is an operation.
    let begin = |label: &str| app.hub.begin(label, &dataset, visit.name(), None);
    let operation = match work {
        Work::Files(review) => {
            let snapshot = review.snapshot.clone().map(Work::Snapshot);
            snapshot.map(|work| begin(&work.label()))
        }
        Work::Property(plans, Some(_)) => Some(begin(&Work::Property(plans.clone(), None).label())),
        _ => Some(begin(&work.label())),
    };
    let mut applied =
        workflow::apply(&pending, &app.runner, socket, visit.name(), passphrase).await;
    applied.result = applied.result.map_err(|problem| match work {
        Work::Property(plans, rewrite)
            if plans.len() + rewrite.iter().len() > 1 && applied.sent =>
        {
            let properties = plans.iter().map(|plan| plan.setting.name());
            let files = rewrite.iter().map(|_| "the rewrite of the files");
            let steps: Vec<_> = properties.chain(files).collect();
            problem.after(&steps, applied.completed)
        }
        // The snapshot is there, but the work on the files did not start.
        Work::Files(review) if review.snapshot.is_some() && applied.completed == 1 => {
            problem.after(&["the snapshot", "the permissions of the files"], 1)
        }
        _ => problem,
    });
    if let (Work::Create { plan, .. }, Some((further, _))) = (work, &pending.further) {
        applied.result = match applied.result {
            Ok(()) => {
                // The same form again would only find the name taken.
                outcome.edit = None;
                outcome.created = Some(plan.name.clone());
                let mut ran = further
                    .run(&app.runner, socket, visit.name(), &plan.name)
                    .await;
                if let Some(Payload::Refused(refused)) = ran.evidence.pop() {
                    outcome.state_title = "Not accepted";
                    outcome.state = refused;
                }
                ran.result
            }
            Err(problem) if applied.sent => Err(problem.after(&further.parts(), 0)),
            Err(problem) => Err(problem),
        };
    }
    let (state, note, native) =
        problem::outcome(applied.result.as_ref(), work.kind(), &dataset, app.start());
    if let Some(job) = applied.evidence.iter().find_map(started) {
        app.show(job);
        tokio::spawn(app.clone().follow());
    }
    // Started before this server could ask, so it is not in the task panel yet.
    if let Err(Problem::Helper(Reason::JobRunning, _)) = applied.result {
        tokio::spawn(app.clone().follow());
    }
    if applied.result.is_err() || operation.is_some() {
        operation
            .unwrap_or_else(|| begin(&work.label()))
            .finish(state, note, native);
    }
    app.forget().await;
    match (applied.evidence.as_slice(), work) {
        ([Payload::Created(created)], Work::Snapshot(plan)) => {
            outcome.state_title = "Snapshots found afterwards";
            outcome.state = created_lines(&plan.names(), created);
        }
        ([Payload::Refused(left)], Work::Key(_)) => {
            outcome.state_title = match applied.result {
                Err(Problem::Helper(Reason::NotShared, _)) => "Not shared",
                _ => "Not mounted, or not seen as mounted",
            };
            outcome.state.clone_from(left);
        }
        (evidence, Work::Property(plans, _)) => {
            outcome.state_title = "Read afterwards";
            for (plan, read) in plans.iter().zip(evidence) {
                let Payload::Rows(rows) = read else { continue };
                let label = match plans.as_slice() {
                    [_] => String::new(),
                    _ => format!("{} of ", plan.setting.name()),
                };
                let below = rows.iter().filter(|r| in_subtree(&r.name, &plan.dataset));
                outcome
                    .state
                    .extend(below.map(|r| {
                        format!("{label}{}: {}", r.name, preview::shown(plan.setting, r))
                    }));
            }
        }
        _ => {}
    }
    if let Err(problem) = applied.result {
        return app
            .refuse(visit, outcome, &problem, work.kind(), &dataset)
            .await;
    }
    let message = match applied.evidence.as_slice() {
        [Payload::Restored(bytes)] => {
            format!("The helper verified {bytes} bytes before publishing the new file.")
        }
        [.., Payload::Job(_)] => {
            "The work goes on in the background. The task panel follows it.".into()
        }
        _ if pending.further.is_some() => {
            "The helper ran each step and read the result back.".into()
        }
        [_, _, ..] => "The helper ran each command and read the result back.".into(),
        _ => "The helper ran the command and read the result back.".into(),
    };
    let outcome = done(outcome, work, message);
    app.outcome(visit, StatusCode::OK, outcome).await
}

fn started(evidence: &Payload) -> Option<&Job> {
    match evidence {
        Payload::Job(job) => job.as_ref(),
        _ => None,
    }
}

/// One line per planned snapshot, in plan order, with its native creation time.
fn created_lines(names: &[String], created: &BTreeMap<String, u64>) -> Vec<String> {
    names
        .iter()
        .map(|name| match created.get(name) {
            Some(secs) => {
                let at = UNIX_EPOCH + Duration::from_secs(*secs);
                format!("{name}, created {}", rfc3339(at))
            }
            None => format!("{name}, not found"),
        })
        .collect()
}
