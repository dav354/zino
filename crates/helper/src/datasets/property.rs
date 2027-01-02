//! Set, inherit or reset one property with one `zfs set` or `zfs inherit`.

use super::{Context, DatasetOperation, Needs, PoolNeeds};
use crate::{Payload, Reason, Response, Root};
use std::collections::BTreeMap;

use zino_core::change::{PropertyChange, Setting, property_rows};
use zino_core::dataset::{self, Settable};
use zino_core::query::Query;
use zino_core::zpool::ReadError;
use zino_system::host::Secret;

impl DatasetOperation for PropertyChange {
    fn needs(&self) -> Option<Needs<'_>> {
        self.well_formed().then(|| Needs {
            datasets: vec![&self.dataset],
            pool: Some(PoolNeeds {
                values: self
                    .action
                    .value()
                    .map(|value| (self.setting, value))
                    .into_iter()
                    .collect(),
                features: Vec::new(),
            }),
        })
    }

    /// Check the plan's rows and the dataset type, then run one `zfs set` or `zfs inherit`.
    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let refuse = Response::refused;
        let root = cx.root;
        let Ok(settable) = read(root, self.setting, &self.dataset).await else {
            return refuse(Reason::StatusFailed);
        };
        // Any change to an ancestor, the dataset or a descendant, even of the source alone.
        if property_rows(&settable, &self.dataset, self.setting).as_ref() != Some(&self.rows) {
            return refuse(Reason::Stale);
        }
        if self.ambiguous() {
            return refuse(Reason::Unsupported);
        }
        if !self.changes() {
            return refuse(Reason::NotAllowed);
        }
        let wrote = cx.zfs(self.args(), Secret::Nothing).await;
        let after = read(root, self.setting, &self.dataset)
            .await
            .ok()
            .and_then(|now| property_rows(&now, &self.dataset, self.setting));
        let reason = match &after {
            _ if wrote.is_err() => Some(Reason::CommandFailed),
            Some(rows) if self.verified(rows) => None,
            _ => Some(Reason::Unverified),
        };
        Response::answer(reason, after.map_or(Payload::None, Payload::Rows))
            .telling(wrote.err().flatten())
    }
}

/// The settable properties, with the default quotas only if the plan is about one.
async fn read(
    root: &impl Root,
    setting: Setting,
    dataset: &str,
) -> Result<BTreeMap<String, Settable>, ReadError> {
    let mut settable = dataset::settable(root.read(Query::Settable).await.capture())?;
    if setting.sourceless() {
        let quotas = root.read(Query::DefaultQuotas(dataset.into())).await;
        dataset::add_default_quotas(&mut settable, quotas.capture())?;
    }
    Ok(settable)
}
