//! Scrub and TRIM through reviewed plans and the helper (ADR 0022).

use std::sync::Arc;

use axum::extract::{Form, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::plans::Taken;
use super::{App, Verifier, blank, datasets, refusal, token, unauthenticated};
use crate::discovery::Discovery;
use crate::helper::{self, Reason, Request as HelperRequest, Unreachable};
use crate::host::{Query, Runner};
use crate::maintenance::{self, Observed, Op};
use crate::view::{self, Control, Maintenance};
use crate::zpool::ReadError;

/// A reviewed operation waiting for Apply, with the state it was planned from.
pub(super) struct Plan {
    op: Op,
    pool: String,
    expect: Observed,
}

impl<R: Runner, V: Verifier> App<R, V> {
    /// Controls from the shared sample; a preview re-reads before planning.
    pub(super) fn maintenance(&self, found: &Discovery, pool: &str) -> Option<Maintenance> {
        let guid = found
            .pools
            .as_ref()
            .ok()?
            .iter()
            .find(|p| p.name == pool)?
            .guid;
        let (tasks, _, error) = self.hub.tasks();
        if error.is_some() || !maintenance::valid_pool_name(pool) {
            return None;
        }
        let tasks: Vec<_> = tasks.into_iter().filter(|t| t.pool == pool).collect();
        // Work under this name with another GUID means the pool was replaced.
        if tasks.iter().any(|t| t.pool_guid != guid) {
            return None;
        }
        Some(Maintenance::new(
            pool,
            &maintenance::summarize(guid, &tasks),
        ))
    }

    /// A fresh unprivileged reading of one pool's state.
    async fn observe(&self, pool: &str) -> Result<Option<Observed>, ReadError> {
        let status = self.runner.run(Query::TaskStatus).await;
        maintenance::observe(status.capture(), pool)
    }
}

#[derive(Deserialize)]
pub(super) struct PreviewForm {
    op: String,
}

/// Build a plan from a fresh reading and show what Apply would run.
pub(super) async fn preview<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    Path(pool): Path<String>,
    Form(form): Form<PreviewForm>,
) -> Response {
    let Some(session) = token(&headers)
        .filter(|_| app.signed_in(&headers))
        .map(str::to_owned)
    else {
        return unauthenticated();
    };
    let Some(socket) = app.writes.get() else {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    };
    let (Some(op), true) = (Op::parse(&form.op), maintenance::valid_pool_name(&pool)) else {
        return (StatusCode::BAD_REQUEST, "Unknown operation or pool name.\n").into_response();
    };
    planned(&app, &session, socket, op, &pool).await
}

async fn planned<R: Runner, V: Verifier>(
    app: &App<R, V>,
    session: &str,
    socket: &std::path::Path,
    op: Op,
    pool: &str,
) -> Response {
    let mut outcome = blank(pool, "Review");
    let (preview, observed) = match crate::preview::maintenance(&app.runner, op, pool).await {
        Ok(previewed) => previewed,
        Err(refusal) => {
            outcome.heading = refusal.heading;
            outcome.problem = Some(refusal.problem);
            outcome.state = refusal.state;
            return app.outcome(datasets::status(refusal.kind), outcome).await;
        }
    };
    outcome.heading = preview.heading;
    outcome.state = preview.state;
    match helper::call(socket, &HelperRequest::hello()).await {
        Ok(hello) if hello.result.is_ok() && !hello.read_only => {}
        Ok(_) => {
            outcome.problem = Some(refusal(Reason::ReadOnly).into());
            return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
        }
        Err(Unreachable::NotRunning) => {
            outcome.problem = Some(
                "No helper is running for your account. Start it in a second terminal with `sudo zfsui helper`, then preview again."
                    .into(),
            );
            outcome.retry = Some(Control::new(pool, op, &observed));
            return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
        }
        Err(Unreachable::NoAnswer) => {
            outcome.problem = Some("The helper did not answer. Nothing was planned.".into());
            return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
        }
    }
    outcome.message = Some(preview.message);
    outcome.command = preview.command;
    outcome.plan = app.plans.insert(
        session,
        Plan {
            op,
            pool: pool.into(),
            expect: observed,
        },
        None,
    );
    if outcome.plan.is_none() {
        outcome.problem = Some("Could not create a plan. Nothing was planned.".into());
        return app
            .outcome(StatusCode::INTERNAL_SERVER_ERROR, outcome)
            .await;
    }
    app.outcome(StatusCode::OK, outcome).await
}

#[derive(Deserialize)]
pub(super) struct ApplyForm {
    plan: String,
}

/// Apply a plan once, after checking it is this session's, recent and still true.
pub(super) async fn apply<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(form): Form<ApplyForm>,
) -> Response {
    let Some(session) = token(&headers)
        .filter(|_| app.signed_in(&headers))
        .map(str::to_owned)
    else {
        return unauthenticated();
    };
    let Some(socket) = app.writes.get() else {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    };
    // Another session can neither use nor discard a plan.
    let plan = match app.plans.take(&form.plan, &session, "") {
        Taken::Ready(plan) => plan,
        Taken::Expired(plan) => {
            let mut outcome = blank(&plan.pool, plan.op.label(&plan.expect));
            outcome.problem = Some("The preview is older than two minutes. Nothing ran.".into());
            outcome.retry = Some(Control::new(&plan.pool, plan.op, &plan.expect));
            return app.outcome(StatusCode::CONFLICT, outcome).await;
        }
        // Maintenance plans never ask for a typed name.
        Taken::Missing | Taken::Unconfirmed(_) => {
            let mut outcome = blank("", "Plan not available");
            outcome.problem = Some(
                "This plan was already applied, belongs to another session or no longer exists. Nothing ran."
                    .into(),
            );
            return app.outcome(StatusCode::GONE, outcome).await;
        }
    };
    let retry = |observed: &Observed| Some(Control::new(&plan.pool, plan.op, observed));
    let mut outcome = blank(&plan.pool, plan.op.label(&plan.expect));
    match app.observe(&plan.pool).await {
        Ok(Some(now)) if now == plan.expect => {}
        Ok(Some(now)) => {
            outcome.problem = Some(refusal(Reason::Stale).into());
            outcome.state = maintenance::describe(&now);
            outcome.retry = retry(&now);
            return app.outcome(StatusCode::CONFLICT, outcome).await;
        }
        Ok(None) => {
            outcome.problem = Some(refusal(Reason::UnknownPool).into());
            return app.outcome(StatusCode::CONFLICT, outcome).await;
        }
        Err(error) => {
            outcome.problem = Some(format!(
                "Could not read pool status: {}. Nothing ran.",
                view::describe(error)
            ));
            return app.outcome(StatusCode::BAD_GATEWAY, outcome).await;
        }
    }
    let answer = helper::call(
        socket,
        &HelperRequest::apply(plan.op, &plan.pool, plan.expect.clone()),
    )
    .await;
    // Let the task panel show the result without waiting for the next sample.
    app.hub.sample(&app.runner).await;
    let status = match answer {
        Ok(response) => {
            if let Some(observed) = &response.evidence {
                outcome.state = maintenance::describe(observed);
            }
            match response.result {
                Ok(()) => {
                    outcome.heading = format!("Done: {}", plan.op.label(&plan.expect));
                    outcome.message =
                        Some("The helper ran the command. The task panel follows the work.".into());
                    StatusCode::OK
                }
                Err(reason) => {
                    outcome.problem = Some(refusal(reason).into());
                    if reason == Reason::Stale {
                        outcome.retry = response.evidence.as_ref().and_then(retry);
                    }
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
                "The helper did not answer within two minutes; the outcome is unknown. Check the pool and the task panel before trying again."
                    .into(),
            );
            StatusCode::GATEWAY_TIMEOUT
        }
    };
    app.outcome(status, outcome).await
}
