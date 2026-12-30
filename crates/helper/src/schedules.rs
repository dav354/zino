//! Timers for scrub, TRIM and self-tests, version 7 of the protocol (ADR 0006).

use std::io;

use tokio::time::Instant;

use super::datasets::Caller;
use super::lock::blocking;
use super::parameters::BUDGET;
use super::shares::Failure;
use super::{Grants, Payload, Reason, Response, Root, ScheduleOp, ScheduleRequest, Writing};
use zino_core::calendar::{self, Calendar, Dates};
use zino_core::query::{Query, SYSTEMCTL};
use zino_core::schedule::selftest::{self, Disk, FileState, Members, OwnFile, SelfTestPlan, Test};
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

async fn read_self_tests(root: &impl Root) -> selftest::Readings {
    let members = Members::read(&root.read(Query::PoolStatus).await);
    let host = root.self_tests(members.paths()).await;
    let units = root.read(selftest::query(&members, &host)).await;
    selftest::Readings {
        members,
        host,
        units,
    }
}

async fn reload(root: &impl Root, lock: &Writing) -> bool {
    root.systemctl(vec!["daemon-reload".into()], lock).await
}

/// Give the unit files of a test these texts, or remove them.
async fn write(root: &impl Root, test: Test, files: &[(usize, FileState)]) -> bool {
    let mut written = true;
    for (index, state) in files {
        let unit = &test.units()[*index];
        written &= root.replace_unit(unit, unit.text(*state)).await;
    }
    written
}

/// Give each timer the file with its time, or remove it. That also takes away what a helper left
/// that was killed.
async fn times(root: &impl Root, own: Vec<OwnFile>, lock: &Writing) -> bool {
    let files = root.timer_files();
    let replace = move || {
        let files = files?;
        let replaced = own.iter().map(|file| {
            let text = OwnFile::text(file.after.as_ref());
            files.replace(&file.timer, text.as_deref())
        });
        // One that fails does not keep the others from going back.
        replaced.fold(Ok(()), io::Result::and)
    };
    blocking(Some(lock), replace).await.is_ok()
}

fn undo(own: Vec<OwnFile>) -> Vec<OwnFile> {
    own.into_iter().map(OwnFile::undo).collect()
}

/// One command switches all disks, since each one makes systemd read every unit again. The next
/// reading decides disk by disk. Wherever this stops, the same request finishes the rest.
async fn self_tests(
    root: &impl Root,
    plan: &SelfTestPlan,
    caller: Caller<'_>,
) -> Result<(), Failure> {
    let before = read_self_tests(root).await.state(plan.test);
    let before = before.map_err(|_| Reason::StatusFailed)?;
    match SelfTestPlan::inspect(&before, &plan.whose, plan.time.clone(), &plan.members()) {
        Ok(current) if current == *plan => {}
        Err(selftest::Refused::Foreign | selftest::Refused::ForeignTime) => {
            return Err(Reason::ForeignFile.into());
        }
        Ok(_) | Err(_) => return Err(Reason::Stale.into()),
    }
    if let Some(time) = &plan.time {
        check(root, time).await?;
    }
    let lock = caller.ready()?;
    let started = Instant::now();
    match plan.on() {
        true => switch_on(root, plan, &before, lock, started).await,
        false => switch_off(root, plan, lock, started).await,
    }
}

/// The disks that are not as wanted, or the commands if no single disk is to blame.
fn left(plan: &SelfTestPlan, reason: Reason, disks: &[Disk]) -> Failure {
    let refused = match disks {
        [] => plan.lines(),
        disks => disks.iter().map(|disk| disk.name.clone()).collect(),
    };
    Failure { reason, refused }
}

/// systemd has read Zino's unit files, and every timer of the plan has its time.
async fn ready(root: &impl Root, plan: &SelfTestPlan) -> bool {
    let now = read_self_tests(root).await;
    now.loaded(plan.test, &plan.disks) && now.state(plan.test).is_ok_and(|now| plan.timed(&now))
}

async fn switch_on(
    root: &impl Root,
    plan: &SelfTestPlan,
    before: &selftest::State,
    lock: &Writing,
    started: Instant,
) -> Result<(), Failure> {
    let writes = plan.writes();
    let former = writes.iter().map(|(index, _)| (*index, plan.files[*index]));
    let former: Vec<_> = former.collect();
    let refused = async |disks: &[Disk]| {
        let now = read_self_tests(root).await.state(plan.test);
        let reason = match now.is_ok_and(|now| now == *before) {
            true => Reason::ScheduleRefused,
            false => Reason::ScheduleUnfinished,
        };
        Err(left(plan, reason, disks))
    };

    // Also without a new file: a helper that was killed may have written them just before.
    let own = plan.own_files(&plan.disks);
    let ready = write(root, plan.test, &writes).await
        && times(root, own.clone(), lock).await
        && reload(root, lock).await
        && ready(root, plan).await;
    if !ready || started.elapsed() >= BUDGET {
        times(root, undo(own), lock).await;
        write(root, plan.test, &former).await;
        reload(root, lock).await;
        return refused(&[]).await;
    }
    let starts = plan.starts();
    if starts.is_empty() {
        return Ok(());
    }

    let switch = plan.switch(true, &starts);
    root.systemctl(switch, lock).await;
    let Ok(now) = read_self_tests(root).await.state(plan.test) else {
        return Err(left(plan, Reason::ScheduleUnfinished, &[]));
    };
    let failed = plan.undone(&now);
    if failed.is_empty() {
        return Ok(());
    }
    // Only these disks go back. One that was half on before stays as it is.
    let new: Vec<_> = failed.iter().filter(|disk| disk.off()).cloned().collect();
    let mut back = false;
    if !new.is_empty() {
        let switch = plan.switch(false, &new);
        root.systemctl(switch, lock).await;
        let own = plan.own_files(&new);
        back = own.iter().any(|file| file.before != file.after);
        times(root, undo(own), lock).await;
    }
    let now = read_self_tests(root).await.state(plan.test);
    if now.is_ok_and(|now| !now.any()) {
        write(root, plan.test, &former).await;
        back = true;
    }
    if back {
        reload(root, lock).await;
    }
    refused(&failed).await
}

/// The files go last: without them `disable` leaves a dangling link and a failed timer.
async fn switch_off(
    root: &impl Root,
    plan: &SelfTestPlan,
    lock: &Writing,
    started: Instant,
) -> Result<(), Failure> {
    let unfinished = |disks: &[Disk]| Err(left(plan, Reason::ScheduleUnfinished, disks));
    if !plan.disks.is_empty() {
        let switch = plan.switch(false, &plan.disks);
        root.systemctl(switch, lock).await;
        let Ok(now) = read_self_tests(root).await.state(plan.test) else {
            return unfinished(&[]);
        };
        let still = plan.undone(&now);
        if !still.is_empty() {
            return unfinished(&still);
        }
        if started.elapsed() >= BUDGET {
            return unfinished(&[]);
        }
        // It fails for each disk without a failed run. Only the last reading counts.
        root.systemctl(plan.forget(), lock).await;
    }
    if started.elapsed() >= BUDGET {
        return unfinished(&[]);
    }
    times(root, plan.own_files(&plan.disks), lock).await;
    write(root, plan.test, &plan.writes()).await;
    if plan.reloads() && !reload(root, lock).await {
        return unfinished(&[]);
    }
    let now = read_self_tests(root).await.state(plan.test);
    match now.is_ok_and(|now| plan.cleaned(&now)) {
        true => Ok(()),
        false => unfinished(&[]),
    }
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
        ScheduleOp::SelfTests(plan) => self_tests(root, &plan, caller).await.into(),
    }
}
