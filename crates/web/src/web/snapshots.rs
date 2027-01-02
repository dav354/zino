//! Form, review and Apply for the snapshots that a schedule takes and deletes.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::auth::WriteSession;
use super::{App, ValidForm, Verifier, checkbox};
use crate::messages::{Kind, problem};
use crate::preview::{Refusal, Refused, read_failed, refuse};
use crate::view::calendar::Runs;
use crate::view::snapshots::{self as view, FIRST, Form};
use crate::view::{Outcome, Step as Stage, difference};
use crate::workflow::plans::Taken;
use crate::workflow::schedules::OFF;
use crate::workflow::snapshots as flow;
use crate::workflow::{self, Problem};
use zino_core::change::in_subtree;
use zino_core::discovery::Discovery;
use zino_core::format::plural;
use zino_core::query::Runner;
use zino_core::reason::Reason;
use zino_core::schedule::policy::{Policies, Policy, Retention};
use zino_core::schedule::snapshots::{self, CONFIG, Named, SnapshotPlan, TIMER, UNITS};
use zino_helper::Payload;

/// What the form asks for.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Submitted {
    dataset: String,
    /// The counts, or `off`.
    keep: String,
    #[serde(default, deserialize_with = "checkbox")]
    recursive: bool,
}

impl Submitted {
    /// `None` is off.
    fn retention(&self) -> Result<Option<Retention>, String> {
        let text = self.keep.trim();
        match text.eq_ignore_ascii_case(OFF) {
            true => Ok(None),
            false => text
                .parse()
                .map(Some)
                .map_err(|bad: zino_core::schedule::policy::BadRetention| bad.to_string()),
        }
    }
}

/// How many datasets are below this one.
fn below(found: &Discovery, dataset: &str) -> u64 {
    let names = found.datasets.iter().flat_map(|all| all.keys());
    names
        .filter(|name| *name != dataset && in_subtree(name, dataset))
        .count() as u64
}

/// What the text of the form means.
fn meaning(found: &Discovery, form: &Submitted) -> Runs {
    let keep = match form.retention() {
        Ok(Some(keep)) => keep,
        Ok(None) => {
            return Runs::note(
                "Nothing takes or deletes snapshots here any more. Those that exist stay.",
            );
        }
        Err(problem) => return Runs::problem(problem),
    };
    let mut runs = Runs::note(&format!(
        "Keeps {}. The oldest goes back {}.",
        keep.words(),
        keep.reach()
    ));
    let total = u64::from(keep.total());
    runs.notes
        .push(match (below(found, &form.dataset), form.recursive) {
            (0, _) => format!("At most {}.", plural(total, "snapshot")),
            (below, true) => format!(
                "{} datasets with up to {} each, {} in all.",
                below + 1,
                plural(total, "snapshot"),
                total * (below + 1)
            ),
            (below, false) => format!(
                "At most {}. Left out: {} below.",
                plural(total, "snapshot"),
                plural(below, "dataset")
            ),
        });
    runs
}

/// One request about the snapshots of a dataset, whose refusals all look alike.
struct Ask<'a, R, V> {
    app: &'a Arc<App<R, V>>,
    session: &'a WriteSession,
    dataset: &'a str,
}

impl<R: Runner, V: Verifier> Ask<'_, R, V> {
    fn outcome(&self) -> Outcome {
        let mut outcome = Outcome::schedules("", view::heading(self.dataset));
        outcome.apply = "/schedules/snapshots/apply";
        outcome
    }

    async fn refuse(&self, outcome: Outcome, problem: &Problem) -> Response {
        self.refuse_as(outcome, problem, Kind::Schedules).await
    }

    async fn refuse_as(&self, outcome: Outcome, problem: &Problem, kind: Kind) -> Response {
        let visit = &self.session.visit;
        self.app
            .refuse(visit, outcome, problem, kind, self.dataset)
            .await
    }

    async fn allowed(&self) -> Result<(), Response> {
        match workflow::schedules::access(self.app.socket()).await {
            Ok(()) => Ok(()),
            Err(denied) => Err(self.refuse(self.outcome(), &Problem::Access(denied)).await),
        }
    }

    /// The form with what was `typed`, or with what the dataset has now.
    async fn form(&self, typed: Option<&Submitted>, refusal: Option<Refusal>) -> Response {
        let state = match flow::state(&self.app.runner).await {
            Ok(state) => state,
            Err(why) => return self.refuse(self.outcome(), &Problem::Planning(why)).await,
        };
        let Some(policies) = &state.policies else {
            let why = flow::refusal(snapshots::Refused::Foreign);
            return self.refuse(self.outcome(), &Problem::Planning(why)).await;
        };
        let now = policies.get(self.dataset);
        let found = self.app.read_now().await;
        let datasets = found.datasets.as_ref().ok();
        // Without a reading nobody knows, so the form stays complete.
        let there = datasets.is_none_or(|all| all.contains_key(self.dataset));
        let refused = match (there, now) {
            (false, None) => Some(refuse(
                Refused::NotFound,
                "The dataset is not there, and it has no policy. Nothing was planned.".into(),
            )),
            (true, None) if !state.sanoid => Some(flow::refusal(snapshots::Refused::Missing)),
            _ => None,
        };
        if let Some(why) = refused {
            return self.refuse(self.outcome(), &Problem::Planning(why)).await;
        }
        let present = || Submitted {
            dataset: self.dataset.into(),
            keep: now.map_or(FIRST.into(), |policy| policy.keep.to_string()),
            recursive: now.is_some_and(|policy| policy.recursive),
        };
        let values = typed.cloned().unwrap_or_else(present);
        // A refusal says what is wrong with the text.
        let runs = refusal.is_none().then(|| meaning(&found, &values));
        let all = self.app.schedules(&found).await;
        let warning = view::others(&all, self.dataset, values.recursive);
        let heading = view::heading(self.dataset);
        let visit = &self.session.visit;
        self.app
            .form(
                visit,
                ("/schedules", &heading),
                refusal,
                |all, frame, status, problem| {
                    let form = Form {
                        dataset: self.dataset,
                        there,
                        on: now.is_some(),
                        keep: values.keep,
                        recursive: values.recursive,
                        runs,
                        warning: warning.filter(|_| there),
                    };
                    view::form(all, frame, status, form, problem)
                },
            )
            .await
    }

    async fn review(&self, form: &Submitted, notice: Option<Problem>) -> Response {
        if let Err(refused) = self.allowed().await {
            return refused;
        }
        let keep = match form.retention() {
            Ok(keep) => keep,
            Err(text) => {
                let why = refuse(Refused::Invalid, format!("{text} Nothing was planned."));
                return self.form(Some(form), Some(why)).await;
            }
        };
        let found = self.app.read_now().await;
        let after = match keep {
            None => None,
            Some(keep) => {
                // Retention destroys snapshots.
                let access = workflow::datasets::access(self.app.socket(), self.dataset).await;
                if let Err(denied) = access {
                    let problem = Problem::Access(denied);
                    return self
                        .refuse_as(self.outcome(), &problem, Kind::Dataset)
                        .await;
                }
                let guid = match &found.datasets {
                    Ok(all) => all.get(self.dataset).map(|dataset| dataset.guid),
                    Err(error) => {
                        let why = read_failed("the datasets", *error);
                        return self.form(Some(form), Some(why)).await;
                    }
                };
                // The plan refuses a name that nobody has.
                Some(Policy {
                    guid: guid.unwrap_or_default(),
                    recursive: form.recursive,
                    keep,
                })
            }
        };
        let plan = match flow::plan(&self.app.runner, self.dataset, after).await {
            Ok(plan) => plan,
            Err(why) => return self.form(Some(form), Some(why)).await,
        };
        let existing = match self.existing(&plan).await {
            Ok(existing) => existing,
            Err(why) => return self.form(Some(form), Some(why)).await,
        };
        let mut outcome = self.outcome();
        outcome.step = Some(Stage::Review);
        outcome.message = Some(match (&plan.after, plan.last) {
            (Some(_), _) => "sanoid checks the new file first. Then it runs every 15 minutes, takes what is due and deletes what is too old, without asking again.".into(),
            (None, false) => "Zino takes the policy out of its file. The others stay.".into(),
            (None, true) => "Zino switches the timer off and removes its files.".into(),
        });
        outcome.state = effects(&found, &plan, &existing);
        let commands = plan.commands();
        outcome.command = (!commands.is_empty()).then(|| commands.join("\n"));
        outcome.differences = differences(&plan);
        if plan.after.is_some() {
            let all = self.app.schedules(&found).await;
            outcome.warning = view::others(&all, self.dataset, form.recursive);
        }
        outcome.confirm = destroys(&plan, &existing).then(|| self.dataset.to_owned());
        let (token, confirm) = (&self.session.token, outcome.confirm.clone());
        let Some(id) = self.app.snapshot_plans.insert(token, plan, confirm) else {
            return self.refuse(outcome, &Problem::NoPlan).await;
        };
        outcome.plan = Some(id);
        if let Some(notice) = notice {
            outcome.notice(&notice, Kind::Schedules, self.dataset, self.app.start());
        }
        let visit = &self.session.visit;
        self.app.outcome(visit, StatusCode::OK, outcome).await
    }

    /// The snapshots that fall under the policy, or that lose the one that ends.
    async fn existing(&self, plan: &SnapshotPlan) -> Result<Vec<Named>, Refusal> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.unwrap_or_default().as_secs();
        let Some(policy) = plan.after.as_ref().or(plan.before.as_ref()) else {
            return Ok(Vec::new());
        };
        let runner = &self.app.runner;
        let (recursive, keep) = (policy.recursive, &policy.keep);
        match snapshots::existing(runner, self.dataset, recursive, keep, now).await {
            Ok(existing) => Ok(existing),
            // Ending deletes nothing, so it also works for a dataset that has gone.
            Err(_) if plan.after.is_none() => Ok(Vec::new()),
            Err(error) => Err(read_failed("the snapshots of this dataset", error)),
        }
    }
}

/// Whether this needs the same confirmation as deleting snapshots.
fn destroys(plan: &SnapshotPlan, existing: &[Named]) -> bool {
    let Some(after) = &plan.after else {
        return false;
    };
    let lowered = plan
        .before
        .as_ref()
        .map(|before| before.keep.lowered(&after.keep));
    lowered.is_some_and(|kinds| !kinds.is_empty())
        || existing.iter().any(|one| one.doomed && !one.kept())
}

fn effects(found: &Discovery, plan: &SnapshotPlan, existing: &[Named]) -> Vec<String> {
    let dataset = &plan.dataset;
    let Some(after) = &plan.after else {
        let mut effects = vec![match existing.len() as u64 {
            0 => "Snapshots that exist stay, and nothing deletes them any more.".into(),
            1 => "1 snapshot stays, and nothing deletes it any more.".into(),
            count => format!("{count} snapshots stay, and nothing deletes them any more."),
        }];
        if plan.last {
            effects.push("It was the last policy, so the timer and its files go too.".into());
        }
        return effects;
    };
    let mut effects = vec![format!(
        "Keeps {}. The oldest goes back {}.",
        after.keep.words(),
        after.keep.reach()
    )];
    let count = below(found, dataset);
    effects.push(match (after.recursive, count) {
        (true, 0) => format!("Covers {dataset} and what is created below it."),
        (true, count) => format!(
            "Covers {dataset}, {} below it and what is created there later.",
            plural(count, "dataset")
        ),
        (false, 0) => format!("Covers {dataset} alone."),
        (false, count) => format!(
            "Covers {dataset} alone, without {} below it.",
            plural(count, "dataset")
        ),
    });
    if let Some(before) = &plan.before {
        let lowered = before.keep.lowered(&after.keep);
        if !lowered.is_empty() {
            effects.push(format!("Keeps fewer than before: {}.", lowered.join(", ")));
        }
        if before.recursive && !after.recursive && count > 0 {
            effects.push(format!(
                "Snapshots below {dataset} stay, and nothing deletes them any more."
            ));
        }
    }
    effects.push("The names of new snapshots hold the time in UTC.".into());
    effects.push(format!(
        "This goes on without Zino. systemctl disable --now {TIMER} ends all policies."
    ));
    let before = plan.before.as_ref();
    let new = |snapshot: &Named| {
        let owner = snapshot.name.split('@').next().unwrap_or_default();
        before.is_none_or(|before| !before.recursive && owner != dataset)
    };
    for snapshot in existing {
        let Named {
            name,
            holds,
            clones,
            ..
        } = snapshot;
        effects.push(match (snapshot.doomed, *holds, clones.is_empty()) {
            (true, 0, true) => format!("Deleted at the next run: {name}"),
            (true, 0, false) => format!(
                "Too old, but stays for its clone {}: {name}",
                clones.join(", ")
            ),
            (true, ..) => format!("Too old, but stays because of a hold: {name}"),
            (false, ..) if new(snapshot) => format!("Falls under the policy: {name}"),
            (false, ..) => continue,
        });
    }
    effects
}

/// The section of the dataset, and the unit files that come or go.
fn differences(plan: &SnapshotPlan) -> Vec<(String, String)> {
    let section = |policy: &Option<Policy>| {
        let mut one = Policies::default();
        if let Some(policy) = policy {
            // The plan has checked the name.
            let _ = one.set(&plan.dataset, policy.clone());
        }
        one.text()
    };
    let lines = difference(&section(&plan.before), &section(&plan.after));
    let policy = (!lines.is_empty()).then(|| (CONFIG.to_owned(), lines));
    let units = plan.writes().into_iter().map(|(index, state)| {
        let unit = &UNITS[index];
        let text = |state| unit.text(state).unwrap_or_default();
        (
            unit.path.to_owned(),
            difference(text(plan.files[index]), text(state)),
        )
    });
    policy.into_iter().chain(units).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    dataset: Option<String>,
}

pub(super) async fn form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(query): ValidForm<Query>,
) -> Result<Response, Response> {
    let ask = Ask {
        app: &app,
        session: &session,
        dataset: query.dataset.as_deref().unwrap_or_default(),
    };
    ask.allowed().await?;
    if query.dataset.is_some() {
        return Ok(ask.form(None, None).await);
    }
    let found = app.read().await;
    let schedules = app.schedules(&found).await;
    let place = ("/schedules", "Snapshots");
    let which = app.form(&session.visit, place, None, |all, frame, status, _| {
        view::dataset(all, frame, status, &schedules)
    });
    Ok(which.await)
}

pub(super) async fn review<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Response {
    let ask = Ask {
        app: &app,
        session: &session,
        dataset: &form.dataset,
    };
    ask.review(&form, None).await
}

/// The same form with what its text means, for browsers without scripts.
pub(super) async fn check<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Result<Response, Response> {
    let ask = Ask {
        app: &app,
        session: &session,
        dataset: &form.dataset,
    };
    ask.allowed().await?;
    Ok(ask.form(Some(&form), None).await)
}

/// Only what the text means, while someone types.
pub(super) async fn live<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Response {
    let found = app.read().await;
    crate::view::calendar::runs(meaning(&found, &form))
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
    super::detached(async move { run(app, session, form).await.into_response() }).await
}

async fn run<R: Runner, V: Verifier>(
    app: Arc<App<R, V>>,
    session: WriteSession,
    form: ApplyForm,
) -> Response {
    let taken = app
        .snapshot_plans
        .take(&form.plan, &session.token, &form.confirm);
    let (plan, notice) = match taken {
        Taken::Ready(plan) => (plan, None),
        Taken::Expired(plan) => (plan, Some(Problem::Expired)),
        Taken::Unconfirmed(plan) => (plan, Some(Problem::Unconfirmed)),
        Taken::Missing => {
            let outcome = Outcome::schedules("", "Plan not available");
            let visit = &session.visit;
            return app
                .refuse(visit, outcome, &Problem::Missing, Kind::Schedules, "")
                .await;
        }
    };
    let ask = Ask {
        app: &app,
        session: &session,
        dataset: &plan.dataset,
    };
    let after = plan.after.as_ref();
    let again = Submitted {
        dataset: plan.dataset.clone(),
        keep: after.map_or(OFF.into(), |policy| policy.keep.to_string()),
        recursive: after.is_some_and(|policy| policy.recursive),
    };
    if notice.is_some() {
        return ask.review(&again, notice).await;
    }
    let person = session.visit.name();
    let label = "change snapshot schedule";
    let operation = app.hub.begin(label, &plan.dataset, person, None);
    let mut applied = workflow::apply(&plan, &app.runner, &session.socket, person, None).await;
    app.forget_schedules().await;
    let result = applied.result.as_ref();
    let (state, note, native) =
        problem::outcome(result, Kind::Schedules, &plan.dataset, app.start());
    operation.finish(state, note, native);
    let mut outcome = ask.outcome();
    outcome.step = Some(Stage::Result);
    match applied.result {
        Ok(()) => {
            outcome.heading = format!("Done: {label} of {}", plan.dataset);
            outcome.message = Some(match after {
                Some(_) => "sanoid takes the first snapshots within 15 minutes.".into(),
                None => "Its snapshots stay until you delete them.".into(),
            });
            app.outcome(&session.visit, StatusCode::OK, outcome).await
        }
        Err(Problem::Changed(None) | Problem::Helper(Reason::Stale, _)) => {
            ask.review(&again, Some(Problem::Changed(None))).await
        }
        Err(problem) => {
            outcome.heading = format!("Not done: {label} of {}", plan.dataset);
            if let Some(Payload::Refused(left)) = applied.evidence.pop() {
                outcome.state_title = "Commands that are left";
                outcome.state = left;
            }
            ask.refuse(outcome, &problem).await
        }
    }
}
