//! Timers for scrub and TRIM through a reviewed plan and the helper (ADR 0006).

use std::path::Path;

use super::{Access, Change, Problem};
use crate::messages::{self, Kind};
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::calendar::{self, Calendar, Dates};
use zino_core::change::Passphrase;
use zino_core::query::Runner;
use zino_core::schedule::timer::{self, Job, Readings, TimerPlan, Wanted};
use zino_helper::{Payload, ScheduleOp, ScheduleRequest};

/// What the field for a time takes beside one.
pub(crate) const OFF: &str = "off";
pub(crate) const CRON: &str = "cron";

/// Whether the helper changes schedules. `socket` is `None` when `serve` is read-only.
pub(crate) async fn access(socket: Option<&Path>) -> Result<(), Access> {
    let request = ScheduleRequest::new(ScheduleOp::MayChange);
    super::ask(socket, &request).await.map(drop)
}

pub(crate) fn refusal(refused: timer::Refused) -> Refusal {
    let (kind, text) = match refused {
        timer::Refused::Read(error) => return read_failed("the schedules of this pool", error),
        timer::Refused::Name => (
            Refused::Invalid,
            "The timers of OpenZFS cannot name this pool. They work only with letters, digits, `_`, `-`, `.` and `:`. Nothing ran.",
        ),
        timer::Refused::NoCron => (
            Refused::Conflict,
            "Cron does not run now, has no such job or works on this pool already. Nothing ran.",
        ),
        timer::Refused::Unchanged => (
            Refused::Conflict,
            "The pool already has this schedule. Nothing ran.",
        ),
        timer::Refused::NotImported => (Refused::NotFound, said(refused)),
        timer::Refused::NoTrim
        | timer::Refused::Masked
        | timer::Refused::NoTimer
        | timer::Refused::Foreign => (Refused::Conflict, said(refused)),
    };
    refuse(kind, text.replace("Nothing ran.", "Nothing was planned."))
}

/// What the helper would answer to it.
fn said(refused: timer::Refused) -> &'static str {
    messages::reason(refused.reason(), Kind::Schedules)
}

pub(crate) async fn plan(
    runner: &impl Runner,
    job: Job,
    pool: &str,
    wanted: Wanted,
) -> Result<TimerPlan, Refusal> {
    let readings = Readings::read(runner, pool).await.map_err(refusal)?;
    TimerPlan::inspect(&readings, job, pool, wanted).map_err(refusal)
}

/// What the text of the form asks for, with the dates of a time.
pub(crate) enum Chosen {
    At(Dates),
    Off,
    Cron,
}

impl Chosen {
    pub(crate) fn wanted(&self) -> Wanted {
        match self {
            Self::At(dates) => Wanted::At(dates.normal.clone()),
            Self::Off => Wanted::Off,
            Self::Cron => Wanted::Cron,
        }
    }
}

/// Read the text of the form; systemd says what a time means.
pub(crate) async fn chosen(runner: &impl Runner, text: &str) -> Result<Chosen, calendar::Refused> {
    let text = text.trim();
    if text.eq_ignore_ascii_case(OFF) {
        return Ok(Chosen::Off);
    }
    if text.eq_ignore_ascii_case(CRON) {
        return Ok(Chosen::Cron);
    }
    calendar::dates(runner, Calendar::parse(text)?)
        .await
        .map(Chosen::At)
}

pub(crate) fn no_time(refused: calendar::Refused) -> Refusal {
    let kind = match refused {
        calendar::Refused::Read(_) => Refused::ReadFailed,
        _ => Refused::Invalid,
    };
    let text = messages::calendar(refused);
    refuse(kind, format!("{text} Nothing was planned."))
}

/// The word for it in the form.
pub(crate) fn text(wanted: &Wanted) -> &str {
    match wanted {
        Wanted::At(time) => time.as_str(),
        Wanted::Off => OFF,
        Wanted::Cron => CRON,
    }
}

impl Change for TimerPlan {
    type Request = ScheduleRequest;

    async fn recheck(
        &self,
        runner: &impl Runner,
        _: &Path,
    ) -> Result<(), (Problem, Option<Payload>)> {
        match plan(runner, self.job, &self.pool, self.wanted.clone()).await {
            Ok(now) if now == *self => Ok(()),
            Ok(_) => Err((Problem::Changed(None), None)),
            Err(refusal) => Err((Problem::Changed(Some(refusal)), None)),
        }
    }

    fn requests(&self, _: Option<Passphrase>) -> Vec<ScheduleRequest> {
        vec![ScheduleRequest::new(ScheduleOp::Timer(Box::new(
            self.clone(),
        )))]
    }
}
