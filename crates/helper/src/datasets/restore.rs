//! Revalidate a restore under its dataset grant before publishing the verified copy.

use std::time::Instant;

use super::{Context, DatasetOperation, Needs, writable};
use crate::grants::recheck;
use crate::{Payload, Reason, Response, Root};
use zino_core::dataset::{self, DatasetKind, RestoreInput, RestorePlan, RestoreReview};
use zino_core::query::Query;

#[derive(PartialEq, Eq)]
struct Identity {
    dataset: u64,
    snapshot: u64,
    mountpoint: String,
}

async fn reading(root: &impl Root, input: &RestoreInput) -> Result<(Identity, u64), Reason> {
    let names = input.names().ok_or(Reason::BadRequest)?;
    let (found, snapshots) = tokio::join!(
        dataset::find(|query| root.read(query), names.dataset),
        root.read(Query::Snapshots(names.dataset.into())),
    );
    let current = found
        .map_err(|_| Reason::StatusFailed)?
        .ok_or(Reason::Stale)?;
    let DatasetKind::Filesystem {
        mounted: true,
        mountpoint,
    } = current.kind
    else {
        return Err(Reason::UnsafeFile);
    };
    let snapshots = dataset::snapshot_guids(snapshots.capture(), names.dataset)
        .map_err(|_| Reason::StatusFailed)?;
    let snapshot = snapshots.get(&input.snapshot).ok_or(Reason::Stale)?;
    Ok((
        Identity {
            dataset: current.guid,
            snapshot: *snapshot,
            mountpoint: mountpoint.value,
        },
        current.available_bytes,
    ))
}

/// Inspecting reads as root but still needs a pool the restore could write to.
impl DatasetOperation for RestoreInput {
    fn needs(&self) -> Option<Needs<'_>> {
        Some(writable(vec![self.names()?.dataset]))
    }

    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let (root, input) = (cx.root, self);
        let result = async {
            let restorer = cx.restorer()?;
            let (identity, available_bytes) = reading(root, input).await?;
            let file = root
                .inspect_file(input.clone(), identity.mountpoint, restorer)
                .await?;
            if file.bytes > available_bytes {
                return Err(Reason::NoSpace);
            }
            Ok(Payload::RestoreReview(RestoreReview {
                plan: RestorePlan {
                    input: input.clone(),
                    dataset_guid: identity.dataset,
                    snapshot_guid: identity.snapshot,
                    file,
                },
                available_bytes,
            }))
        }
        .await;
        result.map_or_else(Response::refused, Response::done)
    }
}

impl DatasetOperation for RestorePlan {
    fn needs(&self) -> Option<Needs<'_>> {
        let dataset = self.input.names()?.dataset;
        self.file.supported().then(|| writable(vec![dataset]))
    }

    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let (root, plan) = (cx.root, self);
        let result = async {
            let restorer = cx.restorer()?;
            if !cx.connected() {
                return Err(Reason::RestoreTimeout);
            }
            let (before, available) = reading(root, &plan.input).await?;
            if before.dataset != plan.dataset_guid || before.snapshot != plan.snapshot_guid {
                return Err(Reason::Stale);
            }
            if plan.file.bytes > available {
                return Err(Reason::NoSpace);
            }
            let publish = root
                .stage_file(
                    plan.input.clone(),
                    before.mountpoint.clone(),
                    plan.file.clone(),
                    cx.caller.deadline,
                    restorer,
                )
                .await?;
            recheck(root, cx.grant).await?;
            if reading(root, &plan.input).await?.0 != before {
                return Err(Reason::Stale);
            }
            if Instant::now() >= cx.caller.deadline || !cx.connected() {
                return Err(Reason::RestoreTimeout);
            }
            publish.finish(cx.caller.connected)?;
            Ok(Payload::Restored(plan.file.bytes))
        }
        .await;
        result.map_or_else(Response::refused, Response::done)
    }
}
