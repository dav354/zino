//! Revalidate a restore under its dataset grant before publishing the verified copy.

use std::time::Instant;

use super::{Grant, Reason, Response, RestoreResult, Root, datasets::recheck, refuse};
use crate::dataset::{self, DatasetKind, RestoreInput, RestorePlan, RestoreReview};
use crate::host::Query;

#[derive(PartialEq, Eq)]
struct Identity {
    dataset: u64,
    snapshot: u64,
    mountpoint: String,
}

async fn reading(root: &impl Root, input: &RestoreInput) -> Result<(Identity, u64), Reason> {
    let names = input.names().ok_or(Reason::BadRequest)?;
    let (datasets, snapshots) = tokio::join!(
        root.read(Query::DatasetList),
        root.read(Query::Snapshots(names.dataset.into())),
    );
    let mut datasets = dataset::list(datasets.capture()).map_err(|_| Reason::StatusFailed)?;
    let current = datasets.remove(names.dataset).ok_or(Reason::Stale)?;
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

fn evidence(result: RestoreResult) -> Response {
    Response {
        ok: true,
        read_only: false,
        reason: None,
        observed: None,
        scope: None,
        created: None,
        rows: None,
        comparison: None,
        restore: Some(result),
    }
}

pub(super) async fn preview(root: &impl Root, input: &RestoreInput) -> Response {
    let result = async {
        let (identity, available_bytes) = reading(root, input).await?;
        let file = root
            .inspect_file(input.clone(), identity.mountpoint)
            .await?;
        if file.bytes > available_bytes {
            return Err(Reason::NoSpace);
        }
        Ok(RestoreResult::Review(RestoreReview {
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
    result.map_or_else(|reason| refuse(false, reason, None), evidence)
}

pub(super) async fn restore(
    root: &impl Root,
    grant: &Grant,
    plan: &RestorePlan,
    deadline: Instant,
    connected: impl Fn() -> bool,
) -> Response {
    let result = async {
        if !connected() {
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
                deadline,
            )
            .await?;
        recheck(root, grant).await?;
        if reading(root, &plan.input).await?.0 != before {
            return Err(Reason::Stale);
        }
        if Instant::now() >= deadline || !connected() {
            return Err(Reason::RestoreTimeout);
        }
        publish.finish(&connected)?;
        Ok(RestoreResult::Verified(plan.file.bytes))
    }
    .await;
    result.map_or_else(|reason| refuse(false, reason, None), evidence)
}
