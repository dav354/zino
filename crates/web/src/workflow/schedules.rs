//! Timers for scrub and TRIM through a reviewed plan and the helper (ADR 0006).

use std::path::Path;

use super::{Access, Change, Problem};
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::change::Passphrase;
use zino_core::query::Runner;
use zino_core::schedule::timer::{self, Job, Readings, TimerPlan, Wanted};
use zino_helper::{Payload, ScheduleOp, ScheduleRequest};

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
            "The timers of OpenZFS cannot name this pool. They work only with letters, digits, `_`, `-`, `.` and `:`.",
        ),
        timer::Refused::NotImported => (Refused::NotFound, "The pool is not imported."),
        timer::Refused::NoTrim => (Refused::Conflict, "No disk of this pool supports TRIM."),
        timer::Refused::NoCron => (
            Refused::Conflict,
            "Cron does not run now, has no such job or works on this pool already.",
        ),
        timer::Refused::Masked => (
            Refused::Conflict,
            "Someone has masked this timer, so systemd does not start it. `systemctl unmask` as root allows it again.",
        ),
        timer::Refused::NoTimer => (
            Refused::Conflict,
            "OpenZFS did not install this timer, or systemd cannot read it.",
        ),
        timer::Refused::Unchanged => (Refused::Conflict, "The pool already has this schedule."),
    };
    refuse(kind, format!("{text} Nothing was planned."))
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

impl Change for TimerPlan {
    type Request = ScheduleRequest;

    async fn recheck(
        &self,
        runner: &impl Runner,
        _: &Path,
    ) -> Result<(), (Problem, Option<Payload>)> {
        match plan(runner, self.job, &self.pool, self.wanted).await {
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
