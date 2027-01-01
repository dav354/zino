//! Enabling the features that a pool lacks through a reviewed plan and the helper (ADR 0055).

use std::path::Path;

use futures_util::future::join;

use super::{Access, Change, Problem};
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::change::Passphrase;
use zino_core::query::{Query, Runner};
use zino_core::upgrade::{self, Host, UpgradePlan};
use zino_helper::{Payload, UpgradeOp, UpgradeRequest};

/// Whether the helper upgrades `pool`. `socket` is `None` when `serve` is read-only.
pub(crate) async fn access(socket: Option<&Path>, pool: &str) -> Result<(), Access> {
    let request = UpgradeRequest::new(UpgradeOp::MayUpgrade(pool.to_owned()));
    super::ask(socket, &request).await.map(drop)
}

/// Why Zino cannot tell what an upgrade of this pool would do.
pub(crate) fn unusable(file: &str) -> String {
    format!(
        "The property `compatibility` names {file}, but `zpool` finds no usable file with this name. `zpool upgrade` would fail."
    )
}

/// Why a suspended pool has nothing to review, and what comes first.
pub(crate) fn suspended(pool: &str) -> String {
    format!(
        "The pool is suspended, so `zpool upgrade` cannot succeed. Once its devices are back, run `zpool clear {pool}`."
    )
}

fn refusal(refused: upgrade::Refused, pool: &str) -> Refusal {
    match refused {
        upgrade::Refused::Read(error) => read_failed("the features of this pool", error),
        upgrade::Refused::NotImported => refuse(
            Refused::NotFound,
            format!("Pool {pool} is not imported. Nothing was planned."),
        ),
        upgrade::Refused::Suspended => refuse(
            Refused::Conflict,
            format!("{} Nothing was planned.", suspended(pool)),
        ),
        upgrade::Refused::Compatibility(file) => refuse(
            Refused::Conflict,
            format!("{} Nothing was planned.", unusable(&file)),
        ),
        upgrade::Refused::Complete => refuse(
            Refused::Conflict,
            "`zpool upgrade` would enable nothing: the pool already has every feature that it enables. Nothing was planned.".into(),
        ),
    }
}

/// The plan, and what the host says about the features in it.
pub(crate) async fn plan(runner: &impl Runner, pool: &str) -> Result<(UpgradePlan, Host), Refusal> {
    let (features, host) = join(runner.run(Query::PoolFeatures), runner.features()).await;
    match UpgradePlan::inspect(&features, &host, pool) {
        Ok(plan) => Ok((plan, host)),
        Err(refused) => Err(refusal(refused, pool)),
    }
}

impl Change for UpgradePlan {
    type Request = UpgradeRequest;

    async fn recheck(
        &self,
        runner: &impl Runner,
        _: &Path,
    ) -> Result<(), (Problem, Option<Payload>)> {
        match plan(runner, &self.pool).await {
            Ok((now, _)) if now == *self => Ok(()),
            Ok(_) => Err((Problem::Changed(None), None)),
            Err(refusal) => Err((Problem::Changed(Some(refusal)), None)),
        }
    }

    fn requests(&self, _: Option<Passphrase>) -> Vec<UpgradeRequest> {
        vec![UpgradeRequest::new(UpgradeOp::Upgrade(Box::new(
            self.clone(),
        )))]
    }
}
