//! Create a filesystem or volume below a granted filesystem with one `zfs create`.

use super::{Context, DatasetOperation, Needs, PoolNeeds, mountpoint::check_new, written};
use crate::{Reason, Response, Root, WithPassphrase};
use zino_core::change::{Create, DEFAULT_VOLBLOCKSIZE, ENCRYPTION_FEATURE};
use zino_core::dataset::{self, DatasetKind};
use zino_core::query::Query;
use zino_system::host::Secret;

impl DatasetOperation for WithPassphrase<Create> {
    fn needs(&self) -> Option<Needs<'_>> {
        let plan = &self.plan;
        (plan.well_formed() && self.passphrase_fits(plan.encrypted)).then(|| Needs {
            datasets: vec![&plan.parent.name, &plan.name],
            pool: Some(PoolNeeds {
                values: plan
                    .properties
                    .iter()
                    .map(|(setting, value)| (*setting, value.as_str()))
                    .collect(),
                features: plan
                    .encrypted
                    .then_some(ENCRYPTION_FEATURE)
                    .into_iter()
                    .collect(),
            }),
        })
    }

    /// Check the parent and the name, then run one `zfs create` and read the result back.
    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let (root, plan) = (cx.root, &self.plan);
        let refuse = Response::refused;
        let Ok(listed) = dataset::list(root.read(Query::DatasetList).await.capture()) else {
            return refuse(Reason::StatusFailed);
        };
        let parent_ok = listed.get(&plan.parent.name).is_some_and(|p| {
            p.guid.to_string() == plan.parent.guid
                && matches!(p.kind, DatasetKind::Filesystem { .. })
        });
        if !parent_ok {
            return refuse(Reason::Stale);
        }
        if listed.contains_key(&plan.name) {
            return refuse(Reason::Exists);
        }
        let Ok(properties) = dataset::properties(
            root.read(Query::DatasetProperties).await.capture(),
            Some(&listed),
        ) else {
            return refuse(Reason::StatusFailed);
        };
        if !properties[&plan.parent.name].unlocked() {
            return refuse(Reason::Unsupported);
        }
        let parent = root.read(Query::SettableOf(plan.parent.name.clone())).await;
        let Ok(before) = dataset::settable(parent.capture()) else {
            return refuse(Reason::StatusFailed);
        };
        if before
            .get(&plan.parent.name)
            .and_then(|p| plan.inheritance(p))
            .as_ref()
            != Some(&plan.inherited)
        {
            return refuse(Reason::Stale);
        }
        if let Some(path) = &plan.mountpoint
            && let Err(reason) = check_new(root, &listed, path).await
        {
            return refuse(reason);
        }
        if plan.encrypted && !cx.connected() {
            return refuse(Reason::NotAllowed);
        }
        let secret = self.passphrase.as_ref();
        let secret = secret.map_or(Secret::Nothing, Secret::Given);
        let wrote = cx.zfs(plan.args(), secret).await;
        written(wrote, verified(root, plan).await)
    }
}

/// The new dataset, its local values, and its key or block size match the plan.
async fn verified(root: &impl Root, plan: &Create) -> bool {
    let listed = dataset::list(root.read(Query::DatasetList).await.capture());
    let settable = dataset::settable(
        root.read(Query::SettableOf(plan.name.clone()))
            .await
            .capture(),
    );
    let (Ok(listed), Ok(settable)) = (listed, settable) else {
        return false;
    };
    if !plan.verified(&listed, &settable) {
        return false;
    }
    let guid = listed[&plan.name].guid;
    match plan.volume {
        None if plan.encrypted => {
            let pool = plan.name.split('/').next().unwrap_or(&plan.name);
            let reading = root.read(Query::Keys(pool.into())).await;
            dataset::keys(reading.capture(), pool).is_ok_and(|keys| {
                keys.get(&plan.name).is_some_and(|key| {
                    key.guid == guid
                        && key.root == plan.name
                        && key.status == "available"
                        && key.format == "passphrase"
                        && key.location == "prompt"
                })
            })
        }
        None => true,
        Some(volume) => {
            let reading = root.read(Query::VolumeBlockSize(plan.name.clone())).await;
            dataset::volume_block_size(reading.capture(), &plan.name, guid)
                == Ok(volume.block_size.unwrap_or(DEFAULT_VOLBLOCKSIZE))
        }
    }
}
