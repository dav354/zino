//! Timers for scrub and TRIM, version 7 of the protocol (ADR 0006).

use tokio::time::Instant;

use super::datasets::Caller;
use super::lock::blocking;
use super::parameters::BUDGET;
use super::shares::Failure;
use super::{Grants, Payload, Reason, Response, Root, ScheduleOp, ScheduleRequest, Writing};
use zino_core::calendar::{self, Calendar, Dates};
use zino_core::query::{Query, SYSTEMCTL};
use zino_core::schedule::timer::{
    self, Found, JOBS, Own, Readings, Refused, Step, TimerPlan, Wanted, query,
};
use zino_core::zpool::ReadError;

/// Everything a plan is built from, as root sees it.
async fn read(root: &impl Root, pool: &str) -> Result<Readings, Refused> {
    let timers = query(pool)?;
    let carriers = JOBS.map(|job| job.carrier(pool));
    let own = blocking(None, {
        let files = root.timer_files();
        move || files.map(|files| carriers.map(|timer| files.read(&timer)))
    });
    let own = own.await.map_err(|_| ReadError::Unavailable);
    Ok(Readings {
        status: root.status().await,
        timers: root.read(timers).await,
        properties: root.read(Query::ScheduleProperties).await,
        files: root.schedule_files().await,
        own: match own {
            Ok(own) => own.map(|own| own.map_err(|_| ReadError::Unavailable)),
            Err(error) => [Err(error), Err(error)],
        },
    })
}

async fn now(root: &impl Root, plan: &TimerPlan) -> Option<Found> {
    plan.now(&read(root, &plan.pool).await.ok()?)
}

/// Write Zino's file for the timer of this plan, or remove it.
async fn file(root: &impl Root, plan: &TimerPlan, time: Option<&Calendar>, lock: &Writing) -> bool {
    let files = root.timer_files();
    let (timer, text) = (plan.job.carrier(&plan.pool), time.map(timer::write));
    let replace = move || files?.replace(&timer, text.as_deref());
    blocking(Some(lock), replace).await.is_ok()
}

/// Run one step. Only reading the host again tells whether it worked.
async fn run(root: &impl Root, plan: &TimerPlan, step: &Step, lock: &Writing) {
    if let Step::Time(time) = step
        && !file(root, plan, time.as_ref(), lock).await
    {
        return;
    }
    match plan.command(step) {
        (SYSTEMCTL, args) => root.systemctl(args, lock).await,
        (_, args) => root.zfs(args, None, lock).await,
    };
}

/// Root asks systemd itself: the time is in its full form and has a date in the future.
async fn check(root: &impl Root, time: &Calendar) -> Result<(), Reason> {
    match Dates::read(&root.read(Query::Calendar(time.clone())).await) {
        Ok(dates) if dates.normal == *time => Ok(()),
        Err(calendar::Refused::Read(_)) => Err(Reason::StatusFailed),
        _ => Err(Reason::CalendarRefused),
    }
}

/// Each step is safe to stop after: the new schedule runs before the former one ends. Whatever is
/// left shows in the next reading, and the same choice then plans only the rest.
async fn change(root: &impl Root, plan: &TimerPlan, caller: Caller<'_>) -> Result<(), Failure> {
    let readings = read(root, &plan.pool).await.map_err(Refused::reason)?;
    let current = TimerPlan::inspect(&readings, plan.job, &plan.pool, plan.wanted.clone());
    if current.map_err(Refused::reason)? != *plan {
        return Err(Reason::Stale.into());
    }
    if let Wanted::At(time) = &plan.wanted {
        check(root, time).await?;
    }
    let lock = caller.ready()?;
    let started = Instant::now();
    // A helper that was killed may have left an unfinished file or an empty directory.
    if plan.found.own == Own::None {
        file(root, plan, None, lock).await;
    }
    let steps = plan.steps();
    for (index, step) in steps.iter().enumerate() {
        if started.elapsed() < BUDGET {
            run(root, plan, step, lock).await;
            let now = now(root, plan).await;
            if now.is_some_and(|now| plan.done(step, &now)) {
                continue;
            }
        }
        for undo in plan.undo(&steps[..=index]) {
            run(root, plan, &undo, lock).await;
        }
        let reason = match now(root, plan).await {
            Some(now) if now == plan.found => Reason::ScheduleRefused,
            _ => Reason::ScheduleUnfinished,
        };
        let refused = steps[index..].iter().map(|step| plan.left(step));
        return Err(Failure {
            reason,
            refused: refused.collect(),
        });
    }
    Ok(())
}

pub(super) async fn schedules(
    root: &impl Root,
    read_only: bool,
    grants: &Grants,
    request: ScheduleRequest,
    caller: Caller<'_>,
) -> Response {
    if !grants.schedules() {
        return Response::refused(Reason::SchedulesNotGranted);
    }
    if read_only {
        return Response::refused(Reason::ReadOnly);
    }
    match request.op {
        ScheduleOp::MayChange => Response::done(Payload::None),
        ScheduleOp::Timer(plan) => change(root, &plan, caller).await.into(),
    }
}
