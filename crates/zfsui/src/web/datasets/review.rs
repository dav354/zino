//! Bind a reviewed change to a session and recheck it before Apply.

use super::{Pending, access, page, session};
use crate::change::{Passphrase, in_subtree};
use crate::format::rfc3339;
use crate::helper::{self, Grant, Payload, Reason, Unreachable};
use crate::host::Runner;
use crate::preview::{self, Refusal, Refused, Work, create::create};
use crate::view::Outcome;
use crate::web::{App, Verifier, blank, plans::Taken, refusal, unauthenticated};
use axum::extract::{Form, State, rejection::FormRejection};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::collections::BTreeMap;

pub(in crate::web) fn status(kind: Refused) -> StatusCode {
    match kind {
        Refused::ReadFailed => StatusCode::BAD_GATEWAY,
        Refused::NotFound => StatusCode::NOT_FOUND,
        Refused::Invalid => StatusCode::BAD_REQUEST,
        Refused::Conflict => StatusCode::CONFLICT,
    }
}

/// Plan the same operation again from fresh readings.
async fn replan<R: Runner, V: Verifier>(
    app: &App<R, V>,
    work: &Work,
    grant: &Grant,
) -> Result<Work, Refusal> {
    let dataset = work.dataset();
    match work {
        Work::Restore(review) => {
            let socket = app.writes.get().ok_or_else(|| Refusal {
                kind: Refused::ReadFailed,
                heading: work.label(),
                problem: "The dataset helper is required. Nothing ran.".into(),
                state: Vec::new(),
            })?;
            super::restore::inspect(socket, grant, review.plan.input.clone()).await
        }
        Work::Destructive(plan) => {
            preview::destructive::preview(&app.runner, &plan.action, &grant.name).await
        }
        Work::Create { plan, preset } => {
            create(
                &app.runner,
                dataset,
                plan.name.clone(),
                *preset,
                plan.volume,
                plan.properties.clone(),
                plan.encrypted,
            )
            .await
        }
        Work::Key(plan) => {
            preview::keys::preview(&app.runner, dataset, plan.action, &grant.name).await
        }
        Work::Clone(plan) => {
            preview::clone::clone_snapshot(&app.runner, &plan.snapshot.name, &plan.name).await
        }
        Work::Snapshot(plan) => preview::snapshot(&app.runner, dataset, plan.recursive, &plan.name)
            .await
            .map(Work::Snapshot),
        Work::Property(plan) => {
            preview::property(&app.runner, dataset, plan.setting, plan.action.clone())
                .await
                .map(Work::Property)
        }
    }
}

/// Check access and size, store the plan and show it, with `notice` as the problem if given.
pub(super) async fn review<R: Runner, V: Verifier>(
    app: &App<R, V>,
    session: &str,
    dataset: &str,
    planned: Result<Work, Refusal>,
    notice: Option<&str>,
) -> Response {
    review_granted(app, session, dataset, planned, notice, None).await
}

pub(super) async fn review_granted<R: Runner, V: Verifier>(
    app: &App<R, V>,
    session: &str,
    dataset: &str,
    planned: Result<Work, Refusal>,
    notice: Option<&str>,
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
            let mut outcome = page(dataset, refusal.heading);
            outcome.problem = Some(refusal.problem);
            outcome.state = refusal.state;
            return app.outcome(status(refusal.kind), outcome).await;
        }
    };
    let mut outcome = page(dataset, preview.heading);
    let fail = |mut outcome: Outcome, status: StatusCode, problem: String| async move {
        outcome.problem = Some(problem);
        app.outcome(status, outcome).await
    };
    let grant = match grant {
        Some(grant) => grant,
        None => match access(app, dataset).await {
            Ok(grant) => grant,
            Err(note) => return fail(outcome, StatusCode::SERVICE_UNAVAILABLE, note).await,
        },
    };
    if let Work::Clone(plan) = &work
        && !in_subtree(&plan.parent.name, &grant.name)
    {
        return fail(
            outcome,
            StatusCode::FORBIDDEN,
            format!(
                "The clone target must be inside {}. Nothing was planned.",
                grant.name
            ),
        )
        .await;
    }
    let request = work.request(&grant, None);
    if !helper::fits_apply(&request, work.passphrase()) {
        let problem = "The plan names too many datasets or files for one request. Choose a smaller subtree or shorter names. Nothing was planned.";
        return fail(outcome, StatusCode::PAYLOAD_TOO_LARGE, problem.into()).await;
    }
    outcome.state_title = preview.state_title;
    outcome.state = preview.state;
    outcome.message = Some(preview.message);
    outcome.command = preview.command;
    outcome.confirm = work.confirm();
    outcome.passphrase = work.passphrase();
    outcome.repeat_passphrase = work.repeat_passphrase();
    outcome.problem = notice.map(str::to_owned);
    let confirm = work.confirm();
    outcome.plan = app
        .changes
        .insert(session, Pending { grant, work }, confirm);
    if outcome.plan.is_none() {
        let problem = "Could not create a plan. Nothing was planned.";
        return fail(outcome, StatusCode::INTERNAL_SERVER_ERROR, problem.into()).await;
    }
    app.outcome(StatusCode::OK, outcome).await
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

impl ApplyForm {
    fn secret(self, work: &Work) -> Result<Option<Passphrase>, &'static str> {
        if !work.passphrase() {
            return if self.passphrase.is_none() && self.repeat_passphrase.is_none() {
                Ok(None)
            } else {
                Err("This plan does not accept a passphrase. Nothing ran.")
            };
        }
        if work.repeat_passphrase() && self.passphrase != self.repeat_passphrase {
            return Err("The passphrases did not match. Nothing ran. Review the operation again.");
        }
        if !work.repeat_passphrase() && self.repeat_passphrase.is_some() {
            return Err("This plan accepts one passphrase. Nothing ran.");
        }
        self.passphrase.filter(Passphrase::valid).map(Some).ok_or(
            "Use a passphrase of 8 to 512 bytes with no control characters. Nothing ran. Review the operation again.",
        )
    }
}

pub(in crate::web) async fn apply<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    headers: HeaderMap,
    form: Result<Form<ApplyForm>, FormRejection>,
) -> Response {
    let Some(session) = session(&app, &headers) else {
        return unauthenticated();
    };
    let Some(socket) = app.writes.get() else {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    };
    let Form(form) = match form {
        Ok(form) => form,
        Err(error) => {
            return (error.status(), "Invalid Apply form. Nothing ran.\n").into_response();
        }
    };
    let pending = match app.changes.take(&form.plan, &session, &form.confirm) {
        Taken::Ready(pending) => pending,
        Taken::Expired(pending) => {
            let mut outcome = page(pending.work.dataset(), pending.work.label());
            outcome.problem = Some("The preview is older than two minutes. Nothing ran.".into());
            return app.outcome(StatusCode::CONFLICT, outcome).await;
        }
        // The typed text is not shown again; a fresh review asks for it anew.
        Taken::Unconfirmed(pending) => {
            let dataset = pending.work.dataset().to_owned();
            let grant = match access(&app, &dataset).await {
                Ok(grant) => grant,
                Err(note) => {
                    let mut outcome = page(&dataset, pending.work.label());
                    outcome.problem = Some(note);
                    return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
                }
            };
            let planned = replan(&app, &pending.work, &grant).await;
            let notice = "The typed name did not match. Nothing ran. Review the plan and type the name again.";
            return review_granted(&app, &session, &dataset, planned, Some(notice), Some(grant))
                .await;
        }
        Taken::Missing => {
            let mut outcome = blank("", "Plan not available");
            outcome.problem = Some(
                "This plan was already applied, belongs to another session or no longer exists. Nothing ran."
                    .into(),
            );
            return app.outcome(StatusCode::GONE, outcome).await;
        }
    };
    let work = &pending.work;
    let dataset = work.dataset().to_owned();
    let mut outcome = page(&dataset, work.label());
    let passphrase = match form.secret(work) {
        Ok(secret) => secret,
        Err(problem) => {
            outcome.problem = Some(problem.into());
            return app.outcome(StatusCode::BAD_REQUEST, outcome).await;
        }
    };
    // The same checks as the preview; any difference means a fresh review.
    let again = replan(&app, work, &pending.grant).await;
    if !again
        .as_ref()
        .is_ok_and(|observed| work.same_plan(observed))
    {
        outcome.problem = Some(match again {
            Err(refusal) => {
                outcome.state = refusal.state;
                refusal
                    .problem
                    .replace("Nothing was planned.", "Nothing ran.")
            }
            Ok(_) => "The dataset changed after the preview. Nothing ran. Review it again.".into(),
        });
        return app.outcome(StatusCode::CONFLICT, outcome).await;
    }
    let request = work.request(&pending.grant, passphrase);
    if !helper::fits(&request) {
        outcome.problem = Some("The request is too large. Nothing ran.".into());
        return app.outcome(StatusCode::PAYLOAD_TOO_LARGE, outcome).await;
    }
    let answer = helper::call(socket, &request).await;
    drop(request);
    // The next page must not show the reading from before the change.
    *app.reading.lock().await = None;
    let status = match answer {
        Ok(response) => {
            if let (Payload::Created(created), Work::Snapshot(plan)) = (&response.evidence, work) {
                outcome.state_title = "Snapshots found afterwards";
                outcome.state = created_lines(&plan.names(), created);
            }
            if let (Payload::Rows(rows), Work::Property(plan)) = (&response.evidence, work) {
                outcome.state_title = "Read afterwards";
                outcome.state = rows
                    .iter()
                    .filter(|r| in_subtree(&r.name, &plan.dataset))
                    .map(|r| format!("{}: {}", r.name, preview::shown(plan.setting, r)))
                    .collect();
            }
            match response.result {
                Ok(()) => {
                    outcome.heading = format!("Done: {}", work.label());
                    outcome.message = Some(match response.evidence {
                        Payload::Restored(bytes) => format!(
                            "The helper verified {bytes} bytes before publishing the new file."
                        ),
                        _ => "The helper ran the command and read the result back.".into(),
                    });
                    StatusCode::OK
                }
                Err(reason) => {
                    outcome.problem = Some(match reason {
                        Reason::Stale => {
                            "The dataset changed after the preview. Nothing ran. Review it again."
                        }
                        Reason::CommandFailed if matches!(work, Work::Create { .. } | Work::Clone(_)) => {
                            "zfs reported a failure. Check whether the dataset exists before trying again."
                        }
                        Reason::CommandFailed if matches!(work, Work::Key(_)) => {
                            "OpenZFS reported a failure. Check the key and mount state before trying again."
                        }
                        Reason::CommandFailed if matches!(work, Work::Destructive(_)) => {
                            "zfs reported a failure. Some data may already have changed. Check the dataset before trying again."
                        }
                        Reason::CommandFailed => {
                            "zfs reported a failure. Check the state read afterwards."
                        }
                        other => refusal(other),
                    }
                    .into());
                    if reason == Reason::CommandFailed {
                        StatusCode::BAD_GATEWAY
                    } else {
                        StatusCode::CONFLICT
                    }
                }
            }
        }
        Err(Unreachable::NotRunning) => {
            outcome.problem = Some("No helper is running for your account. Nothing ran.".into());
            StatusCode::SERVICE_UNAVAILABLE
        }
        Err(Unreachable::NoAnswer) => {
            // The command may have run; never claim either way.
            outcome.problem = Some(
                "The helper did not answer within two minutes. The change may still be running; its outcome is unknown. Check the dataset before trying again.".into(),
            );
            StatusCode::GATEWAY_TIMEOUT
        }
    };
    app.outcome(status, outcome).await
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
