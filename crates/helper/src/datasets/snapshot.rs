//! Create the reviewed snapshots with one `zfs snapshot`.

use std::collections::BTreeMap;
use std::time::UNIX_EPOCH;

use super::{Context, DatasetOperation, Needs, writable};
use crate::{Payload, Reason, Response, Root};
use zino_core::change::Snapshot;
use zino_core::dataset;
use zino_core::query::{Query, Run};
use zino_system::host::Secret;

impl DatasetOperation for Snapshot {
    fn needs(&self) -> Option<Needs<'_>> {
        self.well_formed().then(|| writable(vec![&self.dataset]))
    }

    /// Check the plan against a fresh root reading, then run one `zfs snapshot`.
    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let refuse = Response::refused;
        let root = cx.root;
        let Ok(listed) = dataset::list(root.read(Query::DatasetList).await.capture()) else {
            return refuse(Reason::StatusFailed);
        };
        // A new, missing, renamed or replaced descendant changes the targets.
        let current = zino_core::change::snapshot_targets(&listed, &self.dataset, self.recursive);
        if current.as_ref() != Some(&self.targets) {
            return refuse(Reason::Stale);
        }
        let query = if self.recursive {
            Query::SnapshotTree(self.dataset.clone())
        } else {
            Query::Snapshots(self.dataset.clone())
        };
        let read = |run: Run| dataset::snapshots(run.capture(), &self.dataset, self.recursive);
        let Ok(existing) = read(root.read(query.clone()).await) else {
            return refuse(Reason::StatusFailed);
        };
        let names = self.names();
        if names.iter().any(|n| existing.contains_key(n)) {
            return refuse(Reason::Exists);
        }
        let wrote = cx.zfs(self.args(), Secret::Nothing).await;
        let after = read(root.read(query).await).ok();
        let created = after.map(|after| {
            names
                .iter()
                .filter_map(|n| {
                    let at = after.get(n)?.duration_since(UNIX_EPOCH).ok()?;
                    Some((n.clone(), at.as_secs()))
                })
                .collect::<BTreeMap<_, _>>()
        });
        let reason = match &created {
            _ if wrote.is_err() => Some(Reason::CommandFailed),
            Some(found) if found.len() == names.len() => None,
            _ => Some(Reason::Unverified),
        };
        Response::answer(reason, created.map_or(Payload::None, Payload::Created))
            .telling(wrote.err().flatten())
    }
}
