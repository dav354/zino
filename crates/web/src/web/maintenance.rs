//! Scrub and TRIM through reviewed plans and the helper (ADR 0022).

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::auth::WriteSession;
use super::{App, ValidForm, Verifier, Visit};
use crate::messages::{Kind, problem};
use crate::view::{Control, Outcome};
use crate::workflow::maintenance::{Plan, access};
use crate::workflow::{self, Access, Problem, plans::Taken};
use zino_core::discovery::Discovery;
use zino_core::maintenance::{self, OPS, Op};
use zino_core::query::Runner;
use zino_core::reason::Reason;

impl<R: Runner, V: Verifier> App<R, V> {
    /// Controls from the shared sample; a preview re-reads before planning.
    /// None in read-only mode, for a viewer or while the state of the pool is unknown.
    pub(super) fn controls(&self, visit: &Visit, found: &Discovery, pool: &str) -> Vec<Control> {
        let listed = found.pools.as_ref().ok();
        let Some(guid) = listed.and_then(|all| Some(all.iter().find(|p| p.name == pool)?.guid))
        else {
            return Vec::new();
        };
        let (tasks, _, error) = self.hub.tasks();
        if visit.may_change().is_err()
            || self.writes.get().is_none()
            || error.is_some()
            || self.hub.pool_errors().contains_key(pool)
            || !maintenance::valid_pool_name(pool)
        {
            return Vec::new();
        }
        let tasks: Vec<_> = tasks.into_iter().filter(|t| t.pool == pool).collect();
        // Work under this name with another GUID means the pool was replaced.
        if tasks.iter().any(|t| t.pool_guid != guid) {
            return Vec::new();
        }
        let damaged = self.hub.facts_of(pool).damaged;
        let observed = maintenance::summarize(guid, &tasks, damaged);
        OPS.into_iter()
            .filter(|op| op.allowed(&observed))
            .map(|op| Control::new(pool, op, &observed))
            .collect()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PreviewForm {
    op: String,
}

/// Build a plan from a fresh reading and show what Apply would run.
pub(super) async fn preview<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    Path(pool): Path<String>,
    ValidForm(form): ValidForm<PreviewForm>,
) -> Response {
    let (Some(op), true) = (Op::parse(&form.op), maintenance::valid_pool_name(&pool)) else {
        return (StatusCode::BAD_REQUEST, "Unknown operation or pool name.\n").into_response();
    };
    planned(&app, &session, op, &pool).await
}

async fn planned<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    op: Op,
    pool: &str,
) -> Response {
    let (preview, observed) = match crate::preview::maintenance(&app.runner, op, pool).await {
        Ok(previewed) => previewed,
        Err(refusal) => {
            let outcome = Outcome::pool(pool, refusal.heading.clone());
            let problem = Problem::Planning(refusal);
            return app
                .refuse(&session.visit, outcome, &problem, Kind::Maintenance, pool)
                .await;
        }
    };
    let mut outcome = Outcome::pool(pool, preview.heading);
    outcome.state = preview.state;
    if let Err(denied) = access(&session.socket).await {
        if denied == Access::NotRunning {
            outcome.retry = Some(Control::new(pool, op, &observed));
        }
        let problem = Problem::Access(denied);
        return app
            .refuse(&session.visit, outcome, &problem, Kind::Maintenance, pool)
            .await;
    }
    outcome.message = Some(preview.message);
    outcome.warning = preview.warning;
    outcome.command = preview.command;
    let plan = Plan {
        op,
        pool: pool.into(),
        expect: observed,
    };
    match app.plans.insert(&session.token, plan, None) {
        Some(id) => outcome.plan = Some(id),
        None => {
            return app
                .refuse(
                    &session.visit,
                    outcome,
                    &Problem::NoPlan,
                    Kind::Maintenance,
                    pool,
                )
                .await;
        }
    }
    app.outcome(&session.visit, StatusCode::OK, outcome).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ApplyForm {
    plan: String,
}

/// Apply a plan once, after checking it is this session's, recent and still true.
pub(super) async fn apply<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<ApplyForm>,
) -> Response {
    super::detached(run(app, session, form)).await
}

async fn run<R: Runner, V: Verifier>(
    app: Arc<App<R, V>>,
    session: WriteSession,
    form: ApplyForm,
) -> Response {
    // Another session can neither use nor discard a plan.
    let plan = match app.plans.take(&form.plan, &session.token, "") {
        Taken::Ready(plan) => plan,
        Taken::Expired(plan) => {
            let mut outcome = Outcome::pool(&plan.pool, plan.op.label(&plan.expect));
            outcome.retry = Some(Control::new(&plan.pool, plan.op, &plan.expect));
            return app
                .refuse(
                    &session.visit,
                    outcome,
                    &Problem::Expired,
                    Kind::Maintenance,
                    &plan.pool,
                )
                .await;
        }
        // Maintenance plans never ask for a typed name.
        Taken::Missing | Taken::Unconfirmed(_) => {
            let outcome = Outcome::pool("", "Plan not available");
            return app
                .refuse(
                    &session.visit,
                    outcome,
                    &Problem::Missing,
                    Kind::Maintenance,
                    "",
                )
                .await;
        }
    };
    let label = plan.op.label(&plan.expect);
    let starts = plan.op.starts();
    let operation = app
        .hub
        .begin(label, &plan.pool, session.visit.name(), starts);
    let applied = workflow::apply(
        &plan,
        &app.runner,
        &session.socket,
        session.visit.name(),
        None,
    )
    .await;
    let result = applied.result.as_ref();
    let (state, note, native) =
        problem::outcome(result, Kind::Maintenance, &plan.pool, app.start());
    operation.finish(state, note, native);
    // Let the task panel show the result without waiting for the next sample.
    app.hub.sample(&app.runner).await;
    let observed = applied.evidence.into_iter().next().flatten();
    let mut outcome = Outcome::pool(&plan.pool, label);
    outcome.state = observed
        .as_ref()
        .map(maintenance::describe)
        .unwrap_or_default();
    if let Err(problem) = applied.result {
        // Only a changed pool is worth previewing again right away.
        if matches!(
            problem,
            Problem::Changed(_) | Problem::Helper(Reason::Stale, _)
        ) {
            outcome.retry = observed.map(|now| Control::new(&plan.pool, plan.op, &now));
        }
        return app
            .refuse(
                &session.visit,
                outcome,
                &problem,
                Kind::Maintenance,
                &plan.pool,
            )
            .await;
    }
    outcome.heading = format!("Done: {label}");
    outcome.message = Some("The helper ran the command. The task panel follows the work.".into());
    app.outcome(&session.visit, StatusCode::OK, outcome).await
}
