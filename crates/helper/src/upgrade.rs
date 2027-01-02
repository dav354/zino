//! Enabling the features that a pool lacks, version 9 of the protocol (ADR 0055).

use super::datasets::Caller;
use super::{Grants, Payload, Reason, Response, Root, UpgradeOp, UpgradeRequest};
use zino_core::maintenance::valid_pool_name;
use zino_core::query::Query;
use zino_core::upgrade::{UpgradePlan, enabled};

async fn run(root: &impl Root, plan: &UpgradePlan, caller: Caller<'_>) -> Response {
    let (features, host) = (root.read(Query::PoolFeatures).await, root.features().await);
    match UpgradePlan::inspect(&features, &host, &plan.pool) {
        Ok(now) if now == *plan => {}
        Ok(now) if now.guid != plan.guid => return Response::refused(Reason::IdentityChanged),
        Ok(_) => return Response::refused(Reason::Stale),
        Err(refused) => return Response::refused(refused.reason()),
    }
    let lock = match caller.ready() {
        Ok(lock) => lock,
        Err(reason) => return Response::refused(reason),
    };
    let wrote = root.zpool(plan.args(), lock).await;
    // It enables one feature after the other, so a failure can leave some of them enabled.
    let after = enabled(&root.read(Query::PoolFeatures).await, plan).ok();
    let whole = after.as_ref() == Some(&plan.enables);
    let reason = match wrote {
        Err(_) => Some(Reason::CommandFailed),
        Ok(()) => (!whole).then_some(Reason::Unverified),
    };
    Response::answer(reason, after.map_or(Payload::None, Payload::Upgraded))
        .telling(wrote.err().flatten())
}

pub(super) async fn upgrade(
    root: &impl Root,
    read_only: bool,
    grants: &Grants,
    request: UpgradeRequest,
    caller: Caller<'_>,
) -> Response {
    let pool = request.op.pool();
    if !valid_pool_name(pool) {
        return Response::refused(Reason::InvalidPool);
    }
    if let Err(reason) = grants.upgrades(root, pool).await {
        return Response::refused(reason);
    }
    if read_only {
        return Response::refused(Reason::ReadOnly);
    }
    match &request.op {
        UpgradeOp::MayUpgrade(_) => Response::done(Payload::None),
        UpgradeOp::Upgrade(plan) => run(root, plan, caller).await,
    }
}
