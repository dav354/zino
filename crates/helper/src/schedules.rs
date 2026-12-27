//! Timers for scrub and TRIM, version 7 of the protocol (ADR 0006).

use std::time::Duration;

use tokio::time::Instant;

use super::datasets::Caller;
use super::shares::Failure;
use super::{Grants, Payload, Reason, Response, Root, ScheduleOp, ScheduleRequest, Writing};
use zino_core::query::{Query, SYSTEMCTL};
use zino_core::schedule::timer::{Found, Readings, Refused, Step, TimerPlan, query};

/// After this time no further step starts. It leaves the rest of the 60 seconds that a stopped
/// helper waits for running answers.
const BUDGET: Duration = Duration::from_secs(20);

/// Everything a plan is built from, as root sees it.
async fn read(root: &impl Root, pool: &str) -> Result<Readings, Refused> {
    let timers = query(pool)?;
    Ok(Readings {
        status: root.status().await,
        timers: root.read(timers).await,
        properties: root.read(Query::ScheduleProperties).await,
        files: root.schedule_files().await,
    })
}

async fn now(root: &impl Root, plan: &TimerPlan) -> Option<Found> {
    plan.now(&read(root, &plan.pool).await.ok()?)
}

/// Run one command. Only reading the host again tells whether it worked.
async fn run(root: &impl Root, plan: &TimerPlan, step: Step, lock: &Writing) {
    match plan.command(step) {
        (SYSTEMCTL, args) => root.systemctl(args, lock).await,
        (_, args) => root.zfs(args, None, lock).await,
    };
}

/// Each step is safe to stop after: the new schedule runs before the former one ends. Whatever is
/// left shows in the next reading, and the same choice then plans only the rest.
async fn timer(root: &impl Root, plan: &TimerPlan, caller: Caller<'_>) -> Result<(), Failure> {
    let current = read(root, &plan.pool)
        .await
        .and_then(|readings| TimerPlan::inspect(&readings, plan.job, &plan.pool, plan.wanted));
    match current {
        Ok(current) if current == *plan => {}
        Err(Refused::Name) => return Err(Reason::InvalidPool.into()),
        Err(Refused::Read(_)) => return Err(Reason::StatusFailed.into()),
        Err(Refused::NotImported) => return Err(Reason::UnknownPool.into()),
        Err(Refused::Masked) => return Err(Reason::TimerMasked.into()),
        Err(Refused::NoTimer) => return Err(Reason::TimerMissing.into()),
        Err(Refused::NoTrim) => return Err(Reason::Unsupported.into()),
        Ok(_) | Err(Refused::NoCron | Refused::Unchanged) => return Err(Reason::Stale.into()),
    }
    let lock = caller.ready()?;
    let started = Instant::now();
    let steps = plan.steps();
    for (index, step) in steps.iter().enumerate() {
        if started.elapsed() < BUDGET {
            run(root, plan, *step, lock).await;
            let now = now(root, plan).await;
            if now.is_some_and(|now| plan.done(*step, &now)) {
                continue;
            }
        }
        // A timer that is half on after the first step goes off again. Later ones stay.
        if let (0, Some(undo)) = (index, plan.undo(*step)) {
            run(root, plan, undo, lock).await;
        }
        let reason = match now(root, plan).await {
            Some(now) if now == plan.found => Reason::ScheduleRefused,
            _ => Reason::ScheduleUnfinished,
        };
        let refused = steps[index..].iter().map(|step| plan.line(*step));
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
        ScheduleOp::Timer(plan) => match timer(root, &plan, caller).await {
            Ok(()) => Response::done(Payload::None),
            Err(Failure { reason, refused }) if refused.is_empty() => Response::refused(reason),
            Err(Failure { reason, refused }) => {
                Response::answer(Some(reason), Payload::Refused(refused))
            }
        },
    }
}
