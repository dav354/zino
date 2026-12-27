//! Form, review and Apply for the timers of a pool.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::auth::WriteSession;
use super::{App, ValidForm, Verifier};
use crate::messages::{Kind, problem};
use crate::preview::Refusal;
use crate::view::schedules::{self as view, TimerForm};
use crate::view::{Outcome, Step as Stage};
use crate::workflow::plans::Taken;
use crate::workflow::schedules as flow;
use crate::workflow::{self, Problem};
use zino_core::query::Runner;
use zino_core::reason::Reason;
use zino_core::schedule::timer::{
    FirstRun, Interval, Job, Readings, Step, TimerPlan, Wanted, first_run,
};
use zino_core::schedule::{Schedules, Source, Work};
use zino_helper::Payload;

fn outcome(job: Job, pool: &str) -> Outcome {
    Outcome::schedules(pool, view::heading(job))
}

/// One request about the timers of a pool, whose refusals all look alike.
struct Ask<'a, R, V> {
    app: &'a Arc<App<R, V>>,
    session: &'a WriteSession,
    job: Job,
    pool: &'a str,
}

impl<R: Runner, V: Verifier> Ask<'_, R, V> {
    async fn refuse(&self, outcome: Outcome, problem: &Problem) -> Response {
        let visit = &self.session.visit;
        self.app
            .refuse(visit, outcome, problem, Kind::Schedules, self.pool)
            .await
    }

    async fn allowed(&self) -> Result<(), Response> {
        match flow::access(self.app.socket()).await {
            Ok(()) => Ok(()),
            Err(denied) => {
                let outcome = outcome(self.job, self.pool);
                Err(self.refuse(outcome, &Problem::Access(denied)).await)
            }
        }
    }

    async fn form(&self, chosen: Option<Wanted>, refusal: Option<Refusal>) -> Response {
        let readings = Readings::read(&self.app.runner, self.pool).await;
        let found = match readings.and_then(|all| all.about(self.job, self.pool)) {
            Ok(found) => found,
            Err(refused) => {
                let problem = Problem::Planning(flow::refusal(refused));
                return self.refuse(outcome(self.job, self.pool), &problem).await;
            }
        };
        let place = ("/schedules", view::heading(self.job));
        let visit = &self.session.visit;
        self.app
            .form(visit, place, refusal, |all, frame, status, problem| {
                let form = TimerForm::new(self.job, self.pool, &found, chosen, problem);
                view::timer(all, frame, status, form)
            })
            .await
    }

    async fn which_pool(&self) -> Response {
        self.app.fresh_tasks().await;
        let facts = self.app.hub.facts();
        let place = ("/schedules", view::heading(self.job));
        let visit = &self.session.visit;
        self.app
            .form(visit, place, None, |all, frame, status, _| {
                view::pool(all, frame, status, self.job, &facts)
            })
            .await
    }

    /// When the timer that the plan switches on runs first.
    async fn first(&self, plan: &TimerPlan, interval: Interval) -> &'static str {
        let timer = plan.job.timer(interval, &plan.pool);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let first = match self.app.runner.timer_used(timer).await {
            Ok(used) => first_run(interval, used, now.unwrap_or_default().as_secs()),
            Err(_) => FirstRun::PerhapsWithinAnHour,
        };
        match first {
            _ if !plan.found.timer(interval).packaged(interval) => {
                "If it was on before and a date has passed since, it may run soon after."
            }
            FirstRun::NextDate => "It first runs on the next date.",
            FirstRun::WithinAnHour => {
                "It was on before and a date has passed since, so its first run starts within an hour."
            }
            FirstRun::PerhapsWithinAnHour => {
                "If it was on before and a date has passed since, its first run starts within an hour."
            }
        }
    }

    /// What each step does, in the order of the commands.
    async fn effects(&self, plan: &TimerPlan) -> Vec<String> {
        let mut effects = Vec::new();
        for step in plan.steps() {
            let timer = |interval| plan.job.timer(interval, &plan.pool);
            effects.push(match step {
                Step::Enable(interval) => {
                    let date = view::date(plan.found.timer(interval), interval);
                    let first = self.first(plan, interval).await;
                    format!("{} runs {date}. {first}", timer(interval))
                }
                Step::Disable(interval) => format!("{} goes off.", timer(interval)),
                Step::LeaveCron => format!(
                    "Debian's cron job leaves this pool alone, through the pool property {}. Other pools stay with cron. The property goes with the pool: if another host imports it, cron leaves it alone there too, even without a timer.",
                    plan.job.property()
                ),
                Step::ReturnToCron => format!(
                    "Debian's cron job works on this pool again: {}.",
                    plan.found.cron.as_deref().unwrap_or_default()
                ),
            });
        }
        effects
    }

    async fn review(&self, wanted: Wanted, notice: Option<Problem>) -> Response {
        if let Err(refused) = self.allowed().await {
            return refused;
        }
        let plan = match flow::plan(&self.app.runner, self.job, self.pool, wanted).await {
            Ok(plan) => plan,
            Err(why) => return self.form(Some(wanted), Some(why)).await,
        };
        let mut outcome = outcome(self.job, self.pool);
        outcome.step = Some(Stage::Review);
        outcome.message = Some(match wanted {
            Wanted::Off => "Zino runs these commands one after the other.".into(),
            _ => "The new schedule starts before the former one ends. If a command fails, the pool keeps at least one of them.".into(),
        });
        outcome.state = self.effects(&plan).await;
        let steps = plan.steps().into_iter().map(|step| plan.line(step));
        outcome.command = Some(steps.collect::<Vec<_>>().join("\n"));
        let found = self.app.read_now().await;
        outcome.warning = warning(&plan, &self.app.schedules(&found).await);
        let token = &self.session.token;
        let Some(id) = self.app.timer_plans.insert(token, plan, None) else {
            return self.refuse(outcome, &Problem::NoPlan).await;
        };
        outcome.plan = Some(id);
        if let Some(notice) = notice {
            outcome.notice(&notice, Kind::Schedules, self.pool, self.app.start());
        }
        let visit = &self.session.visit;
        self.app.outcome(visit, StatusCode::OK, outcome).await
    }
}

/// Schedules that stay beside the new one, or that nothing is left.
fn warning(plan: &TimerPlan, all: &Schedules) -> Option<String> {
    let work = match plan.job {
        Job::Scrub => Work::Scrub,
        Job::Trim => Work::Trim,
    };
    let own = [Interval::Weekly, Interval::Monthly].map(|i| plan.job.timer(i, &plan.pool));
    let others = all.schedules.iter().filter_map(|other| {
        match &other.source {
            Source::Timer(name) if !own.contains(name) => Some(name.as_str()),
            _ => None,
        }
        .filter(|_| other.work == work && other.maintains(&plan.pool))
    });
    let others: Vec<_> = others.collect();
    let does = match plan.job {
        Job::Scrub => "scrubs",
        Job::Trim => "trims",
    };
    if !others.is_empty() {
        let names = others.join(", ");
        return Some(format!(
            "{names} also {does} this pool, and Zino leaves it as it is."
        ));
    }
    let offer = match plan.found.cron.is_some() && plan.found.guid.is_some() {
        true => " You can give it to Debian's cron job later.",
        false => "",
    };
    (plan.wanted == Wanted::Off)
        .then(|| format!("As far as Zino can see, nothing {does} this pool after that.{offer}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TimerQuery {
    /// Without one the form asks for it first.
    pool: Option<String>,
    work: Job,
}

pub(super) async fn form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(query): ValidForm<TimerQuery>,
) -> Result<Response, Response> {
    let ask = Ask {
        app: &app,
        session: &session,
        job: query.work,
        pool: query.pool.as_deref().unwrap_or_default(),
    };
    ask.allowed().await?;
    Ok(match query.pool {
        Some(_) => ask.form(None, None).await,
        None => ask.which_pool().await,
    })
}

/// The choices of the form.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Choice {
    Weekly,
    Monthly,
    Off,
    Cron,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Submitted {
    pool: String,
    work: Job,
    when: Choice,
}

pub(super) async fn review<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Response {
    let ask = Ask {
        app: &app,
        session: &session,
        job: form.work,
        pool: &form.pool,
    };
    let wanted = match form.when {
        Choice::Weekly => Wanted::Every(Interval::Weekly),
        Choice::Monthly => Wanted::Every(Interval::Monthly),
        Choice::Off => Wanted::Off,
        Choice::Cron => Wanted::Cron,
    };
    ask.review(wanted, None).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ApplyForm {
    plan: String,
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
    let (plan, expired) = match app.timer_plans.take(&form.plan, &session.token, "") {
        Taken::Ready(plan) => (plan, false),
        Taken::Expired(plan) => (plan, true),
        // These plans never ask for a typed name.
        Taken::Missing | Taken::Unconfirmed(_) => {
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
        job: plan.job,
        pool: &plan.pool,
    };
    if expired {
        return ask.review(plan.wanted, Some(Problem::Expired)).await;
    }
    let person = session.visit.name();
    let label = match plan.job {
        Job::Scrub => "change scrub schedule",
        Job::Trim => "change TRIM schedule",
    };
    let operation = app.hub.begin(label, &plan.pool, person, None);
    let mut applied = workflow::apply(&plan, &app.runner, &session.socket, person, None).await;
    let result = applied.result.as_ref();
    let (state, note) = problem::outcome(result, Kind::Schedules, &plan.pool, app.start());
    operation.finish(state, note);
    let mut outcome = outcome(plan.job, &plan.pool);
    outcome.step = Some(Stage::Result);
    match applied.result {
        Ok(()) => {
            outcome.heading = format!("Done: {label}");
            outcome.message = Some(
                "Zino read every step back from the host. The page of the pool shows the next run."
                    .into(),
            );
            app.outcome(&session.visit, StatusCode::OK, outcome).await
        }
        Err(Problem::Changed(None) | Problem::Helper(Reason::Stale)) => {
            ask.review(plan.wanted, Some(Problem::Changed(None))).await
        }
        Err(problem) => {
            outcome.heading = format!("Not done: {label}");
            if let Some(Payload::Refused(left)) = applied.evidence.pop() {
                outcome.state_title = "Commands that are left";
                outcome.state = left;
            }
            ask.refuse(outcome, &problem).await
        }
    }
}
