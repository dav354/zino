//! Destroy or roll back exactly the reviewed targets.

use super::{Context, DatasetOperation, Needs, writable, written};
use crate::{Reason, Response, Root};
use zino_core::change::{Destructive, DestructiveAction, DestructiveBlocked};
use zino_core::dataset;
use zino_core::query::Query;
use zino_core::share;
use zino_system::host::Secret;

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
        if let DestructiveAction::Dataset(name) = &self.action {
            let datasets = dataset::list(root.read(Query::DatasetList).await.capture());
            let Ok(datasets) = datasets else {
                return Response::refused(Reason::StatusFailed);
            };
            if share::exported(&root.share_files().await, &datasets, name) {
                return Response::refused(Reason::Shared);
            }
        }
        let wrote = cx.zfs(self.args(), Secret::Nothing).await;
        written(wrote, self.verified(|query| root.read(query)).await)
    }
}
