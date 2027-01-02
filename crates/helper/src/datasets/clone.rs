//! Clone a reviewed snapshot to a new dataset inside the same grant.

use super::{Context, DatasetOperation, Needs, writable, written};
use crate::{Reason, Response, Root};
use zino_core::change::{CloneBlocked, CloneSnapshot};
use zino_system::host::Secret;

impl DatasetOperation for CloneSnapshot {
    fn needs(&self) -> Option<Needs<'_>> {
        // The new name lies below its parent, so both ends must be granted.
        self.well_formed()
            .then(|| writable(vec![&self.source.name, &self.name]))
    }

    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let root = cx.root;
        let inspected =
            CloneSnapshot::inspect(|query| root.read(query), &self.snapshot.name, &self.name).await;
        match inspected {
            Ok(current) if &current == self => (),
            Err(CloneBlocked::Read(..)) => return Response::refused(Reason::StatusFailed),
            Err(CloneBlocked::Occupied) => return Response::refused(Reason::Exists),
            _ => return Response::refused(Reason::Stale),
        }
        let wrote = cx.zfs(self.args(), Secret::Nothing).await;
        written(wrote, self.verified(|query| root.read(query)).await)
    }
}
