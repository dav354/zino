//! Form, review and Apply for the timers of a pool.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::auth::WriteSession;
use super::{App, ValidForm, Verifier};
use crate::messages::{self, Kind, problem};
use crate::preview::Refusal;
use crate::view::calendar::Runs;
use crate::view::schedules::{self as view, TimerForm};
use crate::view::{Outcome, Step as Stage, difference};
use crate::workflow::plans::Taken;
use crate::workflow::schedules::{self as flow, Chosen};
use crate::workflow::{self, Problem};
use zino_core::calendar::{Calendar, Dates};
use zino_core::query::{Query, Runner};
use zino_core::reason::Reason;
use zino_core::schedule::timer::{
    self, Found, INTERVALS, Interval, Job, Own, Readings, Step, TimerPlan, Wanted,
};
use zino_core::schedule::{DAY, Schedules, Source};
use zino_helper::Payload;

/// A scrub of a large pool takes about this long, in seconds.
pub(super) const OFTEN: u64 = 2 * DAY;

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

    /// The form with what was `typed`, or with what the pool has now.
    async fn form(&self, typed: Option<&str>, refusal: Option<Refusal>) -> Response {
        let readings = Readings::read(&self.app.runner, self.pool).await;
        let found = match readings.and_then(|all| all.about(self.job, self.pool)) {
            Ok(found) => found,
            Err(refused) => {
                let problem = Problem::Planning(flow::refusal(refused));
                return self.refuse(outcome(self.job, self.pool), &problem).await;
            }
        };
        let suggested = typed.is_none() && self.unscrubbed(&found).await;
        let typed = typed.or(suggested.then_some(view::MONTHLY));
        let current = found.current(self.job);
        let runs = match typed.or(current.as_ref().map(flow::text)) {
            // The refusal says what is wrong with the text.
            Some(text) if refusal.is_none() => Some(self.runs(text).await),
            _ => None,
        };
        let place = ("/schedules", view::heading(self.job));
        let visit = &self.session.visit;
        self.app
            .form(visit, place, refusal, |all, frame, status, problem| {
                let mut form = TimerForm::new(self.job, self.pool, &found, typed, runs, problem);
                if suggested {
                    let note = "Nothing scrubs this pool yet. The time below is a suggestion.";
                    form.notes.push(note.into());
                }
                view::timer(all, frame, status, form)
            })
            .await
    }

    /// Whether this is about scrubs and certainly nothing scrubs the pool, so that the form can
    /// suggest a time.
    async fn unscrubbed(&self, found: &Found) -> bool {
        let off = found.current(self.job) == Some(Wanted::Off) && found.own != Own::Foreign;
        if self.job != Job::Scrub || found.guid.is_none() || !off {
            return false;
        }
        let all = self.app.schedules(&*self.app.read().await).await;
        let work = self.job.work();
        let mut others = all.schedules.iter();
        all.gaps.is_empty() && !others.any(|s| s.work == work && s.maintains(self.pool))
    }

    /// The next runs of what someone typed.
    async fn runs(&self, text: &str) -> Runs {
        match flow::chosen(&self.app.runner, text).await {
            Ok(Chosen::At(dates)) => runs(&dates),
            Ok(Chosen::Off) => Runs::note("No timer and no cron job."),
            Ok(Chosen::Cron) => Runs::note("Debian's cron job decides when."),
            Err(refused) => Runs::problem(messages::calendar(refused)),
        }
    }

    async fn which_pool(&self) -> Response {
        // A dialog shows the last reading, but a new pool can be chosen at once.
        futures_util::future::join(self.app.read(), self.app.fresh_tasks()).await;
        let facts = self.app.hub.facts();
        let place = ("/schedules", view::heading(self.job));
        let visit = &self.session.visit;
        self.app
            .form(visit, place, None, |all, frame, status, _| {
                view::pool(all, frame, status, self.job, &facts)
            })
            .await
    }

    /// When the timer runs first after the plan gave it this time or switched it on.
    async fn first(&self, plan: &TimerPlan, interval: Interval, time: &Calendar) -> &'static str {
        let timer = plan.job.timer(interval, &plan.pool);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.unwrap_or_default().as_secs();
        let next = match self.app.runner.timer_used(timer).await {
            Ok(None) => return "It first runs on the next date.",
            Ok(Some(used)) => {
                let query = Query::calendar_since(time.clone(), used);
                let dates = Dates::read(&self.app.runner.run(query).await);
                dates.ok().and_then(|dates| Some(dates.next.first()?.at))
            }
            Err(_) => None,
        };
        match next {
            Some(next) if next > now => "It first runs on the next date.",
            Some(_) => {
                "A date has passed since it last ran or was last on, so its first run starts within an hour."
            }
            None => {
                "If a date has passed since it last ran or was last on, its first run starts within an hour."
            }
        }
    }

    /// What each step does, in the order of the commands.
    async fn effects(&self, plan: &TimerPlan) -> Vec<String> {
        let first = match (&plan.wanted, plan.timer()) {
            (Wanted::At(time), Some((interval, _))) => self.first(plan, interval, time).await,
            _ => "",
        };
        let steps = plan.steps();
        let enables = steps.iter().any(|step| matches!(step, Step::Enable(_)));
        let carrier = plan.job.carrier(&plan.pool);
        let effect = |step: &Step| match step {
            Step::Time(Some(time)) => {
                let first = if enables { "" } else { first };
                format!("{carrier} gets the time {}. {first}", time.as_str())
            }
            Step::Time(None) => format!("{carrier} has the date of OpenZFS again."),
            Step::Enable(interval) => {
                format!("{} goes on. {first}", plan.job.timer(*interval, &plan.pool))
            }
            Step::Disable(interval) => {
                format!("{} goes off.", plan.job.timer(*interval, &plan.pool))
            }
            Step::LeaveCron => format!(
                "Debian's cron job leaves this pool alone, through the pool property {}. Other pools stay with cron. The property goes with the pool: if another host imports it, cron leaves it alone there too, even without a timer.",
                plan.job.property()
            ),
            Step::ReturnToCron => format!(
                "Debian's cron job works on this pool again: {}.",
                plan.found.cron.as_deref().unwrap_or_default()
            ),
        };
        steps
            .iter()
            .map(|step| effect(step).trim_end().into())
            .collect()
    }

    async fn review(&self, text: &str, notice: Option<Problem>) -> Response {
        if let Err(refused) = self.allowed().await {
            return refused;
        }
        let chosen = match flow::chosen(&self.app.runner, text).await {
            Ok(chosen) => chosen,
            Err(refused) => return self.form(Some(text), Some(flow::no_time(refused))).await,
        };
        let wanted = chosen.wanted();
        let plan = match flow::plan(&self.app.runner, self.job, self.pool, wanted).await {
            Ok(plan) => plan,
            Err(why) => return self.form(Some(text), Some(why)).await,
        };
        let mut outcome = outcome(self.job, self.pool);
        outcome.step = Some(Stage::Review);
        outcome.message = Some(match plan.wanted {
            Wanted::Off => "Zino runs these commands one after the other.".into(),
            _ => "The new schedule starts before the former one ends. If a command fails, the pool keeps at least one of them.".into(),
        });
        if let Chosen::At(dates) = &chosen {
            outcome.runs = Some(runs(dates));
        }
        outcome.state = self.effects(&plan).await;
        let steps = plan.steps();
        let time = steps.iter().find_map(|step| match step {
            Step::Time(time) => Some(time.as_ref()),
            _ => None,
        });
        if let Some(time) = time {
            let before = match &plan.found.own {
                Own::Time(time) => timer::write(time),
                _ => String::new(),
            };
            let changes = difference(&before, &time.map(timer::write).unwrap_or_default());
            if !changes.is_empty() {
                let file = plan.job.own_file(&plan.pool);
                outcome.differences.push((file, changes));
            }
        }
        let lines: Vec<_> = steps.iter().map(|step| plan.line(step)).collect();
        outcome.command = Some(lines.join("\n"));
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

/// The dates of a time, and what is unusual about them. Nothing here stops a change.
fn runs(dates: &Dates) -> Runs {
    let mut runs = Runs::new(dates);
    runs.notes
        .push("Each run starts up to an hour later: OpenZFS spreads its timers.".into());
    if dates.closer_than(OFTEN) {
        runs.notes.push(
            "Warning: these runs are less than two days apart. Each one keeps every disk of the pool busy.".into(),
        );
    }
    runs.notes.extend(ends(dates));
    runs
}

pub(super) fn ends(dates: &Dates) -> Option<String> {
    let left = match dates.ends_after()? {
        1 => "This is its only date".into(),
        left => format!("These {left} are its only dates"),
    };
    Some(format!("Warning: {left}. Nothing runs after that."))
}

/// Schedules that stay beside the new one, or that nothing is left.
fn warning(plan: &TimerPlan, all: &Schedules) -> Option<String> {
    let own = INTERVALS.map(|interval| plan.job.timer(interval, &plan.pool));
    let others = all.schedules.iter().filter_map(|other| {
        match &other.source {
            Source::Timer(name) if !own.contains(name) => Some(name.as_str()),
            _ => None,
        }
        .filter(|_| other.work == plan.job.work() && other.maintains(&plan.pool))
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Submitted {
    pool: String,
    work: Job,
    /// A time, `off` or `cron`.
    when: String,
}

impl Submitted {
    fn ask<'a, R, V>(
        &'a self,
        app: &'a Arc<App<R, V>>,
        session: &'a WriteSession,
    ) -> Ask<'a, R, V> {
        Ask {
            app,
            session,
            job: self.work,
            pool: &self.pool,
        }
    }
}

pub(super) async fn review<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Response {
    form.ask(&app, &session).review(&form.when, None).await
}

/// The same form with the runs of its text, for browsers without scripts.
pub(super) async fn check<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Result<Response, Response> {
    let ask = form.ask(&app, &session);
    ask.allowed().await?;
    Ok(ask.form(Some(&form.when), None).await)
}

/// Only the runs, while someone types.
pub(super) async fn live<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Response {
    let ask = form.ask(&app, &session);
    crate::view::calendar::runs(ask.runs(&form.when).await)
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
        return ask
            .review(flow::text(&plan.wanted), Some(Problem::Expired))
            .await;
    }
    let person = session.visit.name();
    let label = match plan.job {
        Job::Scrub => "change scrub schedule",
        Job::Trim => "change TRIM schedule",
    };
    let way = view::way(&plan);
    let entry = format!("{label} {way}");
    let operation = app.hub.begin(&entry, &plan.pool, person, None);
    let mut applied = workflow::apply(&plan, &app.runner, &session.socket, person, None).await;
    app.forget_schedules().await;
    let result = applied.result.as_ref();
    let (state, note, native) = problem::outcome(result, Kind::Schedules, &plan.pool, app.start());
    operation.finish(state, note, native);
    let mut outcome = outcome(plan.job, &plan.pool);
    outcome.step = Some(Stage::Result);
    match applied.result {
        Ok(()) => {
            outcome.heading = format!("Done: {label}");
            let after = match plan.wanted {
                Wanted::At(_) => "The page of the pool shows the next run.",
                Wanted::Cron => "Cron does not say when the next run is.",
                Wanted::Off => "No timer of OpenZFS and no cron job of Debian does this now.",
            };
            outcome.message = Some(format!(
                "The schedule went {way}. Zino read every step back from the host. {after}"
            ));
            app.outcome(&session.visit, StatusCode::OK, outcome).await
        }
        Err(Problem::Changed(None) | Problem::Helper(Reason::Stale, _)) => {
            let notice = Some(Problem::Changed(None));
            ask.review(flow::text(&plan.wanted), notice).await
        }
        Err(problem) => {
            outcome.heading = format!("Not done: {label}");
            outcome.message = Some(format!("The change was {way}."));
            if let Some(Payload::Refused(left)) = applied.evidence.pop() {
                outcome.state_title = "What is left";
                outcome.state = left;
            }
            ask.refuse(outcome, &problem).await
        }
    }
}
