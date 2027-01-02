//! Review and Apply for the upgrade of a pool.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;

use super::auth::WriteSession;
use super::{App, ValidForm, Verifier};
use crate::messages::{Kind, problem};
use crate::view::Outcome;
use crate::workflow::plans::Taken;
use crate::workflow::{self, Problem, upgrade as flow};
use zino_core::format::plural;
use zino_core::query::{Runner, ZPOOL};
use zino_core::reason::Reason;
use zino_core::upgrade::{Host, UpgradePlan};
use zino_helper::Payload;

pub(crate) const LABEL: &str = "Upgrade pool";

fn outcome(pool: &str, heading: String) -> Outcome {
    let mut outcome = Outcome::pool(pool, heading);
    outcome.apply = "/upgrade/apply";
    outcome
}

/// Each feature with what it is for, since when OpenZFS has it and whether it is used at once.
fn features(plan: &UpgradePlan, host: &Host) -> Vec<String> {
    let line = |name: &String| {
        let about = host.about.as_ref().ok().and_then(|about| about.get(name));
        let text = about.map_or("", |about| about.text.trim_end_matches('.'));
        let release = host.first_release([name.as_str()]);
        let release = release.unwrap_or("release unknown".into());
        let active = match plan.at_once.contains(name) {
            true => ", active at once",
            false => "",
        };
        format!("{name}: {text} ({release}{active})")
    };
    plan.enables.iter().map(line).collect()
}

/// What the operator has to know before the irreversible step, the worst first.
fn warning(plan: &UpgradePlan) -> String {
    let boot = match plan.boot {
        true => {
            "This host starts from the pool. Its boot loader may no longer read it, and then the host does not start.\n"
        }
        false => "",
    };
    let release = match &plan.release {
        Some(release) => {
            format!("The pool then needs {release} or later. Earlier releases can no longer import it.")
        }
        None => "Which release of OpenZFS can then still import the pool is unknown: no compatibility file of this host names all of its features.".into(),
    };
    format!("{boot}{release}")
}

fn message(plan: &UpgradePlan) -> String {
    let count = plural(plan.enables.len() as u64, "feature");
    let mut text = format!(
        "This enables {count} of the installed OpenZFS. A feature can never be turned off again."
    );
    if !matches!(plan.compatibility.as_str(), "" | "-" | "off") {
        text += &format!(
            " The property `compatibility` stays {} and leaves out all others.",
            plan.compatibility
        );
    }
    if plan.health != "ONLINE" {
        text += &format!("\nThe pool is {}.", plan.health);
    }
    if plan.readonly {
        text += "\nThe pool is imported read-only, so `zpool` will refuse the upgrade.";
    }
    if plan.checkpoint {
        text += "\nThe pool has a checkpoint.";
    }
    text
}

async fn refuse<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    outcome: Outcome,
    problem: &Problem,
) -> Response {
    let pool = outcome.pool.clone();
    app.refuse(&session.visit, outcome, problem, Kind::Upgrade, &pool)
        .await
}

async fn planned<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    pool: &str,
    notice: Option<Problem>,
) -> Response {
    let mut outcome = outcome(pool, format!("Review: {LABEL}"));
    if let Err(denied) = flow::access(app.socket(), pool).await {
        return refuse(app, session, outcome, &Problem::Access(denied)).await;
    }
    let (plan, host) = match flow::plan(&app.runner, pool).await {
        Ok(planned) => planned,
        Err(refusal) => {
            return refuse(app, session, outcome, &Problem::Planning(refusal)).await;
        }
    };
    outcome.message = Some(message(&plan));
    outcome.warning = Some(warning(&plan));
    outcome.command = Some(format!("{ZPOOL} {}", plan.args().join(" ")));
    outcome.state_title = "Features to enable";
    outcome.state = features(&plan, &host);
    let confirm = Some(pool.to_owned());
    let Some(id) = app
        .upgrade_plans
        .insert(&session.token, plan, confirm.clone())
    else {
        return refuse(app, session, outcome, &Problem::NoPlan).await;
    };
    outcome.plan = Some(id);
    outcome.confirm = confirm;
    if let Some(notice) = notice {
        outcome.notice(&notice, Kind::Upgrade, pool, app.start());
    }
    app.outcome(&session.visit, StatusCode::OK, outcome).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewForm {
    pool: String,
}

pub(super) async fn review<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<ReviewForm>,
) -> Response {
    planned(&app, &session, &form.pool, None).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ApplyForm {
    plan: String,
    #[serde(default)]
    confirm: String,
}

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
    let taken = app
        .upgrade_plans
        .take(&form.plan, &session.token, &form.confirm);
    let plan = match taken {
        Taken::Ready(plan) => plan,
        Taken::Expired(plan) => {
            return planned(&app, &session, &plan.pool, Some(Problem::Expired)).await;
        }
        Taken::Unconfirmed(plan) => {
            return planned(&app, &session, &plan.pool, Some(Problem::Unconfirmed)).await;
        }
        Taken::Missing => {
            let outcome = outcome("", "Plan not available".into());
            return refuse(&app, &session, outcome, &Problem::Missing).await;
        }
    };
    let person = session.visit.name();
    let operation = app.hub.begin(LABEL, &plan.pool, person, None);
    let mut applied = workflow::apply(&plan, &app.runner, &session.socket, person, None).await;
    app.forget().await;
    let result = applied.result.as_ref();
    let (state, note, native) = problem::outcome(result, Kind::Upgrade, &plan.pool, app.start());
    operation.finish(state, note, native);
    let problem = match applied.result {
        Ok(()) => {
            let mut outcome = outcome(&plan.pool, format!("Done: {LABEL}"));
            outcome.message = Some("Zino read the features back from the pool.".into());
            outcome.state_title = "Enabled now";
            outcome.state = plan.enables;
            return app.outcome(&session.visit, StatusCode::OK, outcome).await;
        }
        Err(Problem::Changed(None) | Problem::Helper(Reason::Stale | Reason::PoolSuspended, _)) => {
            let notice = Some(Problem::Changed(None));
            return planned(&app, &session, &plan.pool, notice).await;
        }
        Err(problem) => problem,
    };
    let mut outcome = outcome(&plan.pool, format!("Not done: {LABEL}"));
    if let Some(Payload::Upgraded(enabled)) = applied.evidence.pop() {
        if enabled.is_empty() {
            outcome.message = Some("None of the features is enabled.".into());
        }
        outcome.state_title = "Enabled now";
        outcome.state = enabled;
    }
    refuse(&app, &session, outcome, &problem).await
}
