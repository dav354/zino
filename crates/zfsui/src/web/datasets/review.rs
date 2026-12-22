//! Render reviews and Apply results of dataset changes from the plan service.

use crate::change::{Passphrase, in_subtree};
use crate::format::rfc3339;
use crate::helper::{Grant, Payload};
use crate::host::Runner;
use crate::messages::Kind;
use crate::preview::{self, Refusal, Work};
use crate::view::Outcome;
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier};
use crate::workflow::{self, Problem, datasets as flow, plans::Taken};
use axum::extract::State;
use axum::response::Response;
use serde::Deserialize;
use std::collections::BTreeMap;

/// Check access and size, store the plan and show it, with `notice` as the problem if given.
pub(super) async fn review<R: Runner, V: Verifier>(
    app: &App<R, V>,
    session: &str,
    dataset: &str,
    planned: Result<Work, Refusal>,
    notice: Option<Problem>,
) -> Response {
    review_granted(app, session, dataset, planned, notice, None).await
}

pub(super) async fn review_granted<R: Runner, V: Verifier>(
    app: &App<R, V>,
    session: &str,
    dataset: &str,
    planned: Result<Work, Refusal>,
    notice: Option<Problem>,
    grant: Option<Grant>,
) -> Response {
    let previewed = match planned {
        Ok(work) => preview::change(&app.runner, &work)
            .await
            .map(|preview| (work, preview)),
        Err(refusal) => Err(refusal),
    };
    let (work, preview) = match previewed {
        Ok(previewed) => previewed,
        Err(refusal) => {
            let outcome = Outcome::dataset(dataset, refusal.heading.clone());
            let problem = Problem::Planning(refusal);
            return app.refuse(outcome, &problem, Kind::Dataset, dataset).await;
        }
    };
    let mut outcome = Outcome::dataset(dataset, preview.heading);
    let kind = work.kind();
    let grant = match grant {
        Some(grant) => grant,
        None => match app.granted(dataset, outcome.heading.clone()).await {
            Ok(grant) => grant,
            Err(page) => return page,
        },
    };
    outcome.state_title = preview.state_title;
    outcome.state = preview.state;
    outcome.message = Some(preview.message);
    outcome.command = preview.command;
    outcome.confirm = work.confirm();
    outcome.passphrase = work.passphrase();
    outcome.repeat_passphrase = work.repeat_passphrase();
    match flow::store(&app.changes, session, work, grant) {
        Ok(plan) => outcome.plan = Some(plan),
        Err(problem) => return app.refuse(outcome, &problem, kind, dataset).await,
    }
    if let Some(notice) = notice {
        outcome.notice(&notice, kind, dataset);
    }
    app.outcome(axum::http::StatusCode::OK, outcome).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct ApplyForm {
    plan: String,
    /// The typed target name, only for irreversible plans.
    #[serde(default)]
    confirm: String,
    /// Wiped when the form is dropped.
    passphrase: Option<Passphrase>,
    repeat_passphrase: Option<Passphrase>,
}

pub(in crate::web) async fn apply<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<ApplyForm>,
) -> Response {
    let (socket, session) = (&session.socket, session.token);
    let pending = match app.changes.take(&form.plan, &session, &form.confirm) {
        Taken::Ready(pending) => pending,
        Taken::Expired(pending) => {
            let work = &pending.work;
            let outcome = Outcome::dataset(work.dataset(), work.label());
            return app
                .refuse(outcome, &Problem::Expired, work.kind(), work.dataset())
                .await;
        }
        // The typed text is not shown again; a fresh review asks for it anew.
        Taken::Unconfirmed(pending) => {
            let dataset = pending.work.dataset().to_owned();
            let grant = match app.granted(&dataset, pending.work.label()).await {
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
                .refuse(outcome, &Problem::Missing, Kind::Dataset, "")
                .await;
        }
    };
    let work = &pending.work;
    let dataset = work.dataset().to_owned();
    let mut outcome = Outcome::dataset(&dataset, work.label());
    let passphrase = match flow::passphrase(work, form.passphrase, form.repeat_passphrase) {
        Ok(passphrase) => passphrase,
        Err(wrong) => {
            let problem = Problem::Passphrase(wrong);
            return app.refuse(outcome, &problem, work.kind(), &dataset).await;
        }
    };
    let applied = workflow::apply(&pending, &app.runner, socket, passphrase).await;
    // The next page must not show the reading from before the change.
    *app.reading.lock().await = None;
    match (&applied.evidence, work) {
        (Some(Payload::Created(created)), Work::Snapshot(plan)) => {
            outcome.state_title = "Snapshots found afterwards";
            outcome.state = created_lines(&plan.names(), created);
        }
        (Some(Payload::Rows(rows)), Work::Property(plan)) => {
            outcome.state_title = "Read afterwards";
            outcome.state = rows
                .iter()
                .filter(|r| in_subtree(&r.name, &plan.dataset))
                .map(|r| format!("{}: {}", r.name, preview::shown(plan.setting, r)))
                .collect();
        }
        _ => {}
    }
    if let Err(problem) = applied.result {
        return app.refuse(outcome, &problem, work.kind(), &dataset).await;
    }
    outcome.heading = format!("Done: {}", work.label());
    outcome.message = Some(match applied.evidence {
        Some(Payload::Restored(bytes)) => {
            format!("The helper verified {bytes} bytes before publishing the new file.")
        }
        _ => "The helper ran the command and read the result back.".into(),
    });
    app.outcome(axum::http::StatusCode::OK, outcome).await
}

/// One line per planned snapshot, in plan order, with its native creation time.
fn created_lines(names: &[String], created: &BTreeMap<String, u64>) -> Vec<String> {
    names
        .iter()
        .map(|name| match created.get(name) {
            Some(secs) => {
                let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(*secs);
                format!("{name}, created {}", rfc3339(at))
            }
            None => format!("{name}, not found"),
        })
        .collect()
}
