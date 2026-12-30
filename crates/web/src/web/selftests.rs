//! Form, review and Apply for the self-tests of disks.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::future::join;
use serde::Deserialize;

use super::auth::WriteSession;
use super::schedules::{OFTEN, ends};
use super::{App, ValidForm, Verifier};
use crate::messages::{self, Kind, problem};
use crate::preview::{Refusal, Refused, refuse};
use crate::view::calendar::Runs;
use crate::view::selftests::{self as view, Form};
use crate::view::{Outcome, Step as Stage, difference, schedules};
use crate::workflow::plans::Taken;
use crate::workflow::schedules::{Chosen, OFF, chosen, no_time};
use crate::workflow::selftests as flow;
use crate::workflow::{self, Problem};
use zino_core::calendar::Calendar;
use zino_core::query::Runner;
use zino_core::reason::Reason;
use zino_core::schedule::selftest::{
    FileState, OwnFile, SelfTestPlan, Times, UNITS, Whose, own_file,
};
use zino_helper::Payload;

const HEADING: &str = "Self-tests";
const NOT_CRON: &str = "Debian's cron job has no self-tests.";

/// One request about self-tests, whose refusals all look alike.
struct Ask<'a, R, V> {
    app: &'a Arc<App<R, V>>,
    session: &'a WriteSession,
    whose: &'a Whose,
}

impl<R: Runner, V: Verifier> Ask<'_, R, V> {
    /// The pool, or nothing for a disk that is in none.
    fn pool(&self) -> &str {
        match self.whose {
            Whose::Pool(pool) => pool,
            Whose::Former(_) => "",
        }
    }

    fn name(&self) -> &str {
        match self.whose {
            Whose::Pool(name) | Whose::Former(name) => name,
        }
    }

    fn outcome(&self) -> Outcome {
        let mut outcome = Outcome::schedules(self.pool(), HEADING);
        outcome.apply = "/schedules/self-tests/apply";
        outcome
    }

    async fn refuse(&self, outcome: Outcome, problem: &Problem) -> Response {
        let visit = &self.session.visit;
        self.app
            .refuse(visit, outcome, problem, Kind::Schedules, self.name())
            .await
    }

    async fn allowed(&self) -> Result<(), Response> {
        match workflow::schedules::access(self.app.socket()).await {
            Ok(()) => Ok(()),
            Err(denied) => Err(self.refuse(self.outcome(), &Problem::Access(denied)).await),
        }
    }

    /// The next runs of what someone typed into the two fields.
    async fn runs(&self, texts: [&str; 2]) -> [Runs; 2] {
        let runner = &self.app.runner;
        let [short, long] = texts.map(|text| chosen(runner, text));
        let (short, long) = join(short, long).await;
        let meet = match (&short, &long) {
            (Ok(Chosen::At(short)), Ok(Chosen::At(long))) => {
                flow::can_meet(runner, short, long).await
            }
            _ => false,
        };
        let said = |chosen, late| match chosen {
            Ok(Chosen::At(dates)) => {
                let mut runs = Runs::new(&dates);
                runs.notes.push(format!(
                    "Each run starts up to {late} later, spread over the disks."
                ));
                runs.notes.extend(ends(&dates));
                (runs, dates.closer_than(OFTEN))
            }
            Ok(Chosen::Off) => (Runs::note("No self-tests."), false),
            Ok(Chosen::Cron) => (Runs::problem(NOT_CRON.into()), false),
            Err(refused) => (Runs::problem(messages::calendar(refused)), false),
        };
        let (mut short, _) = said(short, "an hour");
        let (mut long, often) = said(long, "six hours");
        if often {
            long.notes.push("Warning: these runs are less than two days apart. A long test can take many hours.".into());
        }
        if meet {
            long.notes.push("Warning: a short test can begin while a long one runs. A disk does only one at a time, so the later one does not start.".into());
        }
        short.what = "the short test at ";
        long.what = "the long test at ";
        [short, long]
    }

    /// The form with what was `typed`, or with what the disks have now.
    async fn form(&self, typed: Option<[&str; 2]>, refusal: Option<Refusal>) -> Response {
        let known = flow::state(&self.app.runner).await.and_then(|(state, _)| {
            let there = match self.whose {
                Whose::Pool(pool) => state.pools.contains_key(pool),
                Whose::Former(name) => state.former.iter().any(|(disk, _)| disk.name == *name),
            };
            let unknown = zino_core::schedule::selftest::Refused::Unknown;
            there.then_some(state).ok_or_else(|| flow::refusal(unknown))
        });
        let state = match known {
            Ok(state) => state,
            Err(why) => return self.refuse(self.outcome(), &Problem::Planning(why)).await,
        };
        let texts = match typed {
            Some(typed) => typed.map(str::to_owned),
            None => view::texts(self.whose, &state),
        };
        // Also beside a refusal: they say which of the two texts is wrong.
        let runs = self.runs(texts.each_ref().map(String::as_str)).await;
        let found = self.app.read_now().await;
        let smartd = view::smartd(&self.app.schedules(&found).await);
        let visit = &self.session.visit;
        let place = ("/schedules", HEADING);
        self.app
            .form(visit, place, refusal, |all, frame, status, problem| {
                let form = Form {
                    whose: self.whose,
                    state: &state,
                    smartd: smartd.filter(|_| !self.pool().is_empty()),
                    texts,
                    runs,
                };
                view::form(all, frame, status, form, problem)
            })
            .await
    }

    /// What the two fields ask for; `None` is off.
    async fn times(&self, texts: [&str; 2]) -> Result<Option<Times>, Refusal> {
        let [short, long] = texts.map(|text| chosen(&self.app.runner, text));
        let (short, long) = join(short, long).await;
        match (short.map_err(no_time)?, long.map_err(no_time)?) {
            (Chosen::At(short), Chosen::At(long)) => Ok(Some([short.normal, long.normal])),
            (Chosen::Off, Chosen::Off) => Ok(None),
            (Chosen::Cron, _) | (_, Chosen::Cron) => {
                let text = format!("{NOT_CRON} Nothing was planned.");
                Err(refuse(Refused::Invalid, text))
            }
            _ => Err(refuse(
                Refused::Invalid,
                "The two tests go on and off together. Enter a time or `off` in both fields. Nothing was planned.".into(),
            )),
        }
    }

    /// The plan, and what the disks that it leaves out or could not ask say.
    async fn plan(
        &self,
        times: Option<Times>,
    ) -> Result<(SelfTestPlan, Vec<String>), Result<Refusal, Problem>> {
        let (state, smartctl) = flow::state(&self.app.runner).await.map_err(Ok)?;
        let conflict = |why: &str| Err(Ok(refuse(Refused::Conflict, why.into())));
        let mut notes = Vec::new();
        let mut members = Vec::new();
        if times.is_some() {
            if !smartctl {
                return conflict(
                    "smartctl is not installed. Install smartmontools. Nothing was planned.",
                );
            }
            let support = flow::support(&state, self.pool(), self.app.socket()).await;
            let support = support.map_err(|denied| Err(Problem::Access(denied)))?;
            if support.members.is_empty() && !support.without.is_empty() {
                return conflict("No disk of this pool can test itself. Nothing was planned.");
            }
            if !support.without.is_empty() {
                let names = support.without.join(", ");
                notes.push(format!(
                    "Left out, because they cannot test themselves: {names}."
                ));
            }
            if !support.unknown.is_empty() {
                let names = support.unknown.join(", ");
                notes.push(format!(
                    "Included, although they do not say now whether they can test themselves: {names}."
                ));
            }
            let nameless = state.nameless.get(self.pool()).map_or(0, Vec::len);
            if nameless > 0 {
                notes.push(format!(
                    "Left out, because /dev/disk/by-id has no usable name for them: {nameless}."
                ));
            }
            members = support.members;
        }
        let plan = SelfTestPlan::inspect(&state, self.whose, times, &members);
        Ok((plan.map_err(|why| Ok(flow::refusal(why)))?, notes))
    }

    async fn review(&self, texts: [&str; 2], notice: Option<Problem>) -> Response {
        if let Err(refused) = self.allowed().await {
            return refused;
        }
        let times = match self.times(texts).await {
            Ok(times) => times,
            Err(why) => return self.form(Some(texts), Some(why)).await,
        };
        let on = times.is_some();
        let (plan, notes) = match self.plan(times).await {
            Ok(planned) => planned,
            Err(Ok(why)) => return self.form(Some(texts), Some(why)).await,
            Err(Err(problem)) => return self.refuse(self.outcome(), &problem).await,
        };
        let mut outcome = self.outcome();
        outcome.step = Some(Stage::Review);
        outcome.message = Some(match on {
            true => "Zino writes the files below, lets systemd read them and switches on the timers that are off. If a disk fails, only its timers go back.".into(),
            false => "Zino switches the timers off. The results in the disks stay.".into(),
        });
        outcome.state = effects(&plan);
        outcome.state.extend(notes);
        outcome.command = Some(plan.lines().join("\n"));
        for (index, state) in plan.writes() {
            let unit = &UNITS[index];
            let text = |sign: &str, state: FileState| {
                let lines = unit.text(state).unwrap_or_default().lines();
                lines
                    .map(|line| format!("{sign} {line}"))
                    .collect::<Vec<_>>()
            };
            let lines = [text("-", plan.files[index]), text("+", state)].concat();
            outcome
                .differences
                .push((unit.path.into(), lines.join("\n")));
        }
        outcome.differences.extend(own_files(&plan));
        if on {
            outcome.runs = self.runs(texts).await.into();
        }
        let found = self.app.read_now().await;
        let smartd = view::smartd(&self.app.schedules(&found).await);
        outcome.warning = match (on, smartd) {
            (true, smartd) => smartd,
            (false, None) if !plan.disks.is_empty() => {
                Some("As far as Zino can see, nothing tests these disks after that.".into())
            }
            (false, _) => None,
        };
        let token = &self.session.token;
        let Some(id) = self.app.self_test_plans.insert(token, plan, None) else {
            return self.refuse(outcome, &Problem::NoPlan).await;
        };
        outcome.plan = Some(id);
        if let Some(notice) = notice {
            outcome.notice(&notice, Kind::Schedules, self.name(), self.app.start());
        }
        let visit = &self.session.visit;
        self.app.outcome(visit, StatusCode::OK, outcome).await
    }
}

fn effects(plan: &SelfTestPlan) -> Vec<String> {
    let names: Vec<_> = plan.disks.iter().map(|disk| disk.name.as_str()).collect();
    let names = names.join(", ");
    let mut effects = Vec::new();
    if plan.on() {
        let (on, new): (Vec<_>, _) = plan.disks.iter().partition(|disk| disk.on());
        for (disks, does) in [
            (new, "These disks test themselves"),
            (on, "These disks get new times"),
        ] {
            let names: Vec<_> = disks.iter().map(|disk| disk.name.as_str()).collect();
            if !names.is_empty() {
                effects.push(format!("{does}: {}.", names.join(", ")));
            }
        }
        if plan
            .files
            .iter()
            .any(|file| matches!(file, FileState::Former(_)))
        {
            effects.push(
                "A former release of Zino wrote the unit files. The new ones count for every disk with self-tests.".into(),
            );
        }
        effects.extend([
            "A long test can take many hours. If a scrub runs then, both take longer.".into(),
            "If a timer was on before and a date has passed since, its first run starts within one hour, that of a long test within six.".into(),
            "The page of each disk shows the result from the log of the disk.".into(),
        ]);
    } else {
        if !plan.disks.is_empty() {
            effects.push(format!(
                "No more self-tests for {names}. A test that runs now goes on."
            ));
        }
        if plan.last {
            effects.push("No other disk uses the unit files, so they go too.".into());
        }
    }
    effects
}

/// Zino's files with a time. The same change of many disks is shown once.
fn own_files(plan: &SelfTestPlan) -> Vec<(String, String)> {
    let mut changes: Vec<(String, Vec<String>)> = Vec::new();
    for file in plan.own_files(&plan.disks) {
        let [before, after] = [&file.before, &file.after]
            .map(|time| OwnFile::text(time.as_ref()).unwrap_or_default());
        let lines = difference(&before, &after);
        if lines.is_empty() {
            continue;
        }
        match changes.iter_mut().find(|(known, _)| *known == lines) {
            Some((_, timers)) => timers.push(file.timer),
            None => changes.push((lines, vec![file.timer])),
        }
    }
    let shown = changes.into_iter().map(|(lines, timers)| {
        let more = match timers.len() - 1 {
            0 => String::new(),
            1 => " and the same for one more timer".into(),
            more => format!(" and the same for {more} more timers"),
        };
        (format!("{}{more}", own_file(&timers[0])), lines)
    });
    shown.collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Query {
    pool: Option<String>,
    disk: Option<String>,
}

fn whose(pool: Option<String>, disk: Option<String>) -> Option<Whose> {
    pool.map(Whose::Pool).or(disk.map(Whose::Former))
}

pub(super) async fn form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(query): ValidForm<Query>,
) -> Result<Response, Response> {
    let whose = whose(query.pool, query.disk);
    let nobody = Whose::Pool(String::new());
    let ask = Ask {
        app: &app,
        session: &session,
        whose: whose.as_ref().unwrap_or(&nobody),
    };
    ask.allowed().await?;
    if whose.is_some() {
        return Ok(ask.form(None, None).await);
    }
    let facts = app.hub.facts();
    let place = ("/schedules", HEADING);
    let which = app.form(&session.visit, place, None, |all, frame, status, _| {
        schedules::pool(all, frame, status, None, &facts)
    });
    Ok(which.await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Submitted {
    pool: Option<String>,
    disk: Option<String>,
    /// A time or `off`.
    short: String,
    long: String,
}

impl Submitted {
    fn whose(&self) -> Whose {
        whose(self.pool.clone(), self.disk.clone()).unwrap_or(Whose::Pool(String::new()))
    }

    fn texts(&self) -> [&str; 2] {
        [&self.short, &self.long]
    }
}

pub(super) async fn review<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Response {
    let ask = Ask {
        app: &app,
        session: &session,
        whose: &form.whose(),
    };
    ask.review(form.texts(), None).await
}

/// The same form with the runs of its texts, for browsers without scripts.
pub(super) async fn check<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Result<Response, Response> {
    let ask = Ask {
        app: &app,
        session: &session,
        whose: &form.whose(),
    };
    ask.allowed().await?;
    Ok(ask.form(Some(form.texts()), None).await)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Test {
    Short,
    Long,
}

/// Only the runs of one test, while someone types. The other one counts for the warning.
pub(super) async fn live<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    Path(test): Path<Test>,
    ValidForm(form): ValidForm<Submitted>,
) -> Response {
    let ask = Ask {
        app: &app,
        session: &session,
        whose: &form.whose(),
    };
    let [short, long] = ask.runs(form.texts()).await;
    crate::view::calendar::runs(match test {
        Test::Short => short,
        Test::Long => long,
    })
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
    let (plan, expired) = match app.self_test_plans.take(&form.plan, &session.token, "") {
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
        whose: &plan.whose,
    };
    let texts = match &plan.times {
        Some(times) => times.each_ref().map(Calendar::as_str),
        None => [OFF, OFF],
    };
    if expired {
        return ask.review(texts, Some(Problem::Expired)).await;
    }
    let person = session.visit.name();
    let label = "change self-tests";
    let operation = app.hub.begin(label, ask.name(), person, None);
    let mut applied = workflow::apply(&plan, &app.runner, &session.socket, person, None).await;
    app.forget_schedules().await;
    let result = applied.result.as_ref();
    let (state, note) = problem::outcome(result, Kind::Schedules, ask.name(), app.start());
    operation.finish(state, note);
    let mut outcome = ask.outcome();
    outcome.step = Some(Stage::Result);
    match applied.result {
        Ok(()) => {
            outcome.heading = format!("Done: {label}");
            outcome.message = Some("Zino read every timer back from the host.".into());
            app.outcome(&session.visit, StatusCode::OK, outcome).await
        }
        Err(Problem::Changed(None) | Problem::Helper(Reason::Stale)) => {
            ask.review(texts, Some(Problem::Changed(None))).await
        }
        Err(problem) => {
            outcome.heading = format!("Not done: {label}");
            if let Some(Payload::Refused(left)) = applied.evidence.pop() {
                outcome.state_title = "Disks or commands that are left";
                outcome.state = left;
            }
            ask.refuse(outcome, &problem).await
        }
    }
}
