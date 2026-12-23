//! A read-only native comparison, after the socket has checked its explicit grant.

use super::datasets::{Context, DatasetOperation, Needs};
use super::{Payload, Reason, Response, Root};
use zino_core::dataset::{self, Compare, DatasetKind};
use zino_core::query::Query;
use zino_core::zpool::ReadError;

#[derive(PartialEq, Eq)]
struct Reading {
    dataset: u64,
    from: u64,
    to: Option<u64>,
    mountpoint: String,
}

async fn read(root: &impl Root, dataset: &str, input: &Compare) -> Result<Reading, Reason> {
    let (datasets, snapshots) = tokio::join!(
        root.read(Query::DatasetList),
        root.read(Query::Snapshots(dataset.into())),
    );
    let mut datasets = dataset::list(datasets.capture()).map_err(|_| Reason::StatusFailed)?;
    let current = datasets.remove(dataset).ok_or(Reason::Stale)?;
    let DatasetKind::Filesystem {
        mounted: true,
        mountpoint,
    } = current.kind
    else {
        return Err(Reason::Unsupported);
    };
    if !mountpoint.value.starts_with('/') {
        return Err(Reason::Unsupported);
    }
    let snapshots =
        dataset::snapshot_guids(snapshots.capture(), dataset).map_err(|_| Reason::StatusFailed)?;
    let guid = |name| snapshots.get(name).copied().ok_or(Reason::Stale);
    Ok(Reading {
        dataset: current.guid,
        from: guid(&input.from)?,
        to: input.to.as_ref().map(guid).transpose()?,
        mountpoint: mountpoint.value,
    })
}

/// Comparing only reads, so it needs no writable pool.
impl DatasetOperation for Compare {
    fn needs(&self) -> Option<Needs<'_>> {
        Some(Needs {
            datasets: vec![self.dataset()?],
            pool: None,
        })
    }

    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let (root, input) = (cx.root, self);
        let deny = Response::refused;
        let Some(dataset) = input.dataset() else {
            return deny(Reason::BadRequest);
        };
        let before = match read(root, dataset, input).await {
            Ok(reading) => reading,
            Err(reason) => return deny(reason),
        };
        let output = root
            .read(Query::Diff {
                from: input.from.clone(),
                to: input.to.clone(),
            })
            .await;
        let comparison = match dataset::compare::parse(output.capture(), &before.mountpoint) {
            Ok(comparison) => comparison,
            Err(ReadError::Truncated) => return deny(Reason::OutputLimit),
            Err(ReadError::TimedOut) => return deny(Reason::TimedOut),
            Err(_) => return deny(Reason::StatusFailed),
        };
        // Never return names from an observation that crossed a replacement or remount.
        if read(root, dataset, input).await.as_ref() != Ok(&before) {
            return deny(Reason::Stale);
        }
        Response::done(Payload::Comparison(comparison))
    }
}
