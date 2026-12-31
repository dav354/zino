//! Move a filesystem, and those that inherit its mountpoint, to another path.

use std::collections::BTreeMap;

use super::{Context, DatasetOperation, Needs, writable, written};
use crate::{Reason, Response, Root};
use zino_core::change::{MountBlocked, MountpointChange, Move, check_free};
use zino_core::dataset::{self, Dataset};
use zino_core::query::Query;
use zino_core::share;
use zino_system::host::Secret;

impl DatasetOperation for MountpointChange {
    fn needs(&self) -> Option<Needs<'_>> {
        self.well_formed()
            .then(|| writable(self.moves.iter().map(|m| m.dataset.name.as_str()).collect()))
    }

    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let (root, refuse) = (cx.root, Response::refused);
        let list = async || dataset::list(root.read(Query::DatasetList).await.capture());
        let Ok(listed) = list().await else {
            return refuse(Reason::StatusFailed);
        };
        let inspect = |listed: &_| Self::inspect(listed, self.dataset(), self.path.as_deref());
        match inspect(&listed) {
            Ok(current) if &current == self => (),
            Err(MountBlocked::Taken { .. }) => return refuse(Reason::MountpointInUse),
            _ => return refuse(Reason::Stale),
        }
        let files = root.share_files().await;
        let shared = |m: &Move| share::exported(&files, &listed, &m.dataset.name);
        if self.moves.iter().any(shared) {
            return refuse(Reason::Shared);
        }
        if let Err(reason) = root.check_mountpoint(self.target().into()).await {
            return refuse(reason);
        }
        let wrote = cx.zfs(self.args(), Secret::Nothing).await;
        let after = list().await;
        // OpenZFS unmounts everything first, and gives up if a program still uses something.
        if let Err(native) = &wrote
            && after
                .as_ref()
                .is_ok_and(|now| inspect(now).as_ref() == Ok(self))
        {
            return refuse(Reason::InUse).telling(native.clone());
        }
        written(wrote, after.is_ok_and(|now| self.verified(&now)))
    }
}

/// Whether a new filesystem may be mounted at `path`.
pub(super) async fn check_new(
    root: &impl Root,
    listed: &BTreeMap<String, Dataset>,
    path: &str,
) -> Result<(), Reason> {
    check_free(listed, path, &[]).map_err(|_| Reason::MountpointInUse)?;
    root.check_mountpoint(path.into()).await
}
