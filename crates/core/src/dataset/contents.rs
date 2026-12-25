//! Whether a read-only dataset still has the same files.

use std::collections::BTreeSet;

use super::{BTreeMap, ReadError, decimal, decode, snapshot_state};
use crate::query::{Query, Run};

/// What a rollback changes in a read-only dataset, but no new or destroyed snapshot.
pub struct Contents {
    snapshots: BTreeSet<u64>,
    /// None without a snapshot. A rollback then has no older state to go back to.
    newest: Option<Written>,
}

#[derive(PartialEq, Eq)]
struct Written {
    /// The snapshot it is measured from.
    since: u64,
    bytes: u64,
    referenced: u64,
}

impl Contents {
    pub async fn read<F: Future<Output = Run> + Send>(
        read: impl Fn(Query) -> F,
        dataset: &str,
    ) -> Result<Self, ReadError> {
        let snapshots = identities(&read, dataset).await?;
        let newest = match snapshots.values().max() {
            Some((_, since, name)) => Some(written(&read, dataset, *since, name).await?),
            None => None,
        };
        let snapshots = snapshots.into_keys().collect();
        Ok(Self { snapshots, newest })
    }

    /// Whether nobody rolled the dataset back since this reading.
    pub async fn unchanged<F: Future<Output = Run> + Send>(
        &self,
        read: impl Fn(Query) -> F,
        dataset: &str,
    ) -> Result<bool, ReadError> {
        let Some(before) = &self.newest else {
            return Ok(true);
        };
        let now = identities(&read, dataset).await?;
        let left = now
            .values()
            .filter(|(_, guid, _)| self.snapshots.contains(guid));
        // Without any of them it cannot be told.
        let Some((_, since, name)) = left.max() else {
            return Ok(false);
        };
        let now = written(&read, dataset, *since, name).await?;
        Ok(if now.since == before.since {
            now == *before
        } else {
            // The newest one is gone. A rollback leaves nothing written since its target.
            now.bytes != 0 && now.referenced == before.referenced
        })
    }
}

/// The snapshots by GUID, with their order.
async fn identities<F: Future<Output = Run> + Send>(
    read: &impl Fn(Query) -> F,
    dataset: &str,
) -> Result<BTreeMap<u64, (u64, u64, String)>, ReadError> {
    let native = read(Query::SnapshotState {
        anchor: dataset.into(),
        recursive: false,
    })
    .await;
    let found = snapshot_state(native.capture(), dataset, false)?.into_iter();
    Ok(found
        .map(|(name, state)| (state.guid, (state.txg, state.guid, name)))
        .collect())
}

async fn written<F: Future<Output = Run> + Send>(
    read: &impl Fn(Query) -> F,
    dataset: &str,
    since: u64,
    snapshot: &str,
) -> Result<Written, ReadError> {
    let query = Query::written(dataset, snapshot);
    let native = read(query).await;
    let mut found = decode(native.capture(), "zfs get", |record, _| {
        let written = record
            .properties
            .iter()
            .find(|(key, _)| key.starts_with("written@"));
        let (_, written) = written.ok_or(ReadError::InvalidOutput)?;
        Ok(Written {
            since,
            bytes: decimal(&written.value)?,
            referenced: record.bytes("referenced")?.value,
        })
    })?;
    found.remove(dataset).ok_or(ReadError::InconsistentIdentity)
}
