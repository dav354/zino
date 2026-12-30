//! Self-tests of disks through a reviewed plan and the helper (ADR 0006).

use std::path::Path;

use futures_util::future::join;
use futures_util::{StreamExt, stream};

use super::{Access, Change, Problem};
use crate::messages::{self, Kind};
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::calendar::Dates;
use zino_core::change::Passphrase;
use zino_core::query::{Query, Runner};
use zino_core::reason::Reason;
use zino_core::schedule::selftest::{self, Members, Readings, SelfTestPlan, State};
use zino_core::smart::Smart;
use zino_helper::{Payload, ScheduleOp, ScheduleRequest};

/// As many disks answer at the same time.
const AT_ONCE: usize = 8;

pub(crate) fn refusal(refused: selftest::Refused) -> Refusal {
    let (kind, text) = match refused {
        selftest::Refused::Unknown => (
            Refused::NotFound,
            "The pool is not imported, or nothing is planned for this disk.",
        ),
        selftest::Refused::Foreign => (
            Refused::Conflict,
            "Someone changed a file /etc/systemd/system/zino-selftest-* by hand, so Zino leaves them alone. Delete it to let Zino write it again; a drop-in of `systemctl edit` may stay.",
        ),
        selftest::Refused::ForeignTime => (
            Refused::Conflict,
            messages::reason(Reason::ForeignFile, Kind::Schedules),
        ),
        selftest::Refused::NoDisk => (
            Refused::Conflict,
            "Zino found no disk of this pool that it can name in /dev/disk/by-id.",
        ),
        selftest::Refused::Unchanged => {
            (Refused::Conflict, "The disks already have this schedule.")
        }
    };
    let text = text.trim_end_matches(" Nothing ran.");
    refuse(kind, format!("{text} Nothing was planned."))
}

pub(crate) async fn state(runner: &impl Runner) -> Result<(State, bool), Refusal> {
    let members = Members::read(&runner.run(Query::PoolStatus).await);
    let host = runner.self_tests(members.paths()).await;
    let units = runner.run(selftest::query(&members, &host)).await;
    let smartctl = host.smartctl;
    let readings = Readings {
        members,
        host,
        units,
    };
    let state = readings.state();
    let failed = |error| read_failed("the self-tests of disks", error);
    Ok((state.map_err(failed)?, smartctl))
}

/// Whether a short test can begin while a long one runs, in the next year or as far as systemd
/// answers. That is only a warning.
pub(crate) async fn can_meet(runner: &impl Runner, short: &Dates, long: &Dates) -> bool {
    let ahead = |dates: &Dates| runner.run(Query::CalendarAhead(dates.normal.clone()));
    let (short, long) = join(ahead(short), ahead(long)).await;
    match (Dates::read(&short), Dates::read(&long)) {
        (Ok(short), Ok(long)) => selftest::can_meet(&short, &long),
        _ => false,
    }
}

/// What the disks of a pool say about self-tests.
#[derive(Default)]
pub(crate) struct Support {
    /// The members to test.
    pub(crate) members: Vec<String>,
    /// Disks that cannot test themselves.
    pub(crate) without: Vec<String>,
    /// Disks that do not say it, or sleep.
    pub(crate) unknown: Vec<String>,
}

pub(crate) async fn support(
    state: &State,
    pool: &str,
    socket: Option<&Path>,
) -> Result<Support, Access> {
    let disks = state.pools.get(pool).cloned().unwrap_or_default();
    // Owned, or the compiler cannot send the future to another thread.
    let ask = disks.into_iter().map(async |disk| {
        let guid = disk.guids.first().and_then(|guid| guid.parse().ok());
        let smart = super::disk::smart(socket, pool, guid.unwrap_or_default()).await;
        (disk, smart)
    });
    let answers: Vec<_> = stream::iter(ask).buffered(AT_ONCE).collect().await;
    let mut support = Support::default();
    for (disk, smart) in answers {
        let can = match smart {
            Ok(Smart::Report(report)) => report.self_tests,
            Ok(Smart::Unsupported) => Some(false),
            Ok(Smart::Asleep | Smart::Missing) | Err(Access::Refused(_)) => None,
            Err(access) => return Err(access),
        };
        match can {
            Some(false) => {
                support.without.push(disk.name);
                continue;
            }
            Some(true) => {}
            None => support.unknown.push(disk.name),
        }
        support.members.extend(disk.guids);
    }
    Ok(support)
}

impl Change for SelfTestPlan {
    type Request = ScheduleRequest;

    async fn recheck(
        &self,
        runner: &impl Runner,
        _: &Path,
    ) -> Result<(), (Problem, Option<Payload>)> {
        let now = state(runner).await.and_then(|(state, _)| {
            Self::inspect(&state, &self.whose, self.times.clone(), &self.members()).map_err(refusal)
        });
        match now {
            Ok(now) if now == *self => Ok(()),
            Ok(_) => Err((Problem::Changed(None), None)),
            Err(refusal) => Err((Problem::Changed(Some(refusal)), None)),
        }
    }

    fn requests(&self, _: Option<Passphrase>) -> Vec<ScheduleRequest> {
        let op = ScheduleOp::SelfTests(Box::new(self.clone()));
        vec![ScheduleRequest::new(op)]
    }
}
