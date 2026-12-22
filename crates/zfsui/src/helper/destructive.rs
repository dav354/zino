//! Destroy or roll back exactly the reviewed targets.

use super::datasets::{Context, DatasetOperation, Needs, writable, written};
use super::{Reason, Response, Root};
use crate::change::{Destructive, DestructiveBlocked};
use crate::host::Run;

impl DatasetOperation for Destructive {
    fn needs(&self) -> Option<Needs<'_>> {
        // The helper derives the entire result again before using any reviewed targets.
        self.well_formed()
            .then(|| writable(vec![&self.dataset.name]))
    }

    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let root = cx.root;
        let inspected = self
            .action
            .inspect(|query| root.read(query), &cx.grant.name)
            .await;
        match inspected {
            Ok(current) if &current == self => (),
            Err(DestructiveBlocked::Read(..)) => return Response::refused(Reason::StatusFailed),
            _ => return Response::refused(Reason::Stale),
        }
        let success = matches!(root.zfs(self.args()).await, Run::Success { .. });
        written(success, self.verified(|query| root.read(query)).await)
    }
}
