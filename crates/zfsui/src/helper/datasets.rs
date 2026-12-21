//! Dataset operations under the explicit `--datasets` grant (ADR 0023).

use std::collections::BTreeMap;

use super::{DatasetOp, DatasetRequest, Grant, Reason, Response, Root, refuse};
use crate::change::{
    Create, DEFAULT_VOLBLOCKSIZE, PropertyChange, Setting, Snapshot, in_subtree, property_rows,
};
use crate::dataset::{self, valid_name};
use crate::host::{Query, Run};
use crate::zpool::parse_pools;

/// Why `--datasets` cannot be served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantError {
    /// Not a filesystem or volume name.
    InvalidName,
    /// No such filesystem or volume is imported.
    Missing,
    /// The native reading failed or disagreed with itself.
    Unreadable,
}

/// Read the name, pool GUID and dataset GUID of `name` as root.
pub async fn resolve(root: &impl Root, name: &str) -> Result<Grant, GrantError> {
    if !valid_name(name) {
        return Err(GrantError::InvalidName);
    }
    let listed = dataset::list(root.read(Query::DatasetList).await.capture())
        .map_err(|_| GrantError::Unreadable)?;
    let target = listed.get(name).ok_or(GrantError::Missing)?;
    let pool = name.split('/').next().unwrap_or(name);
    let pools = parse_pools(root.read(Query::PoolList).await.capture(), None)
        .map_err(|_| GrantError::Unreadable)?;
    let pool = pools
        .iter()
        .find(|p| p.name == pool)
        .ok_or(GrantError::Unreadable)?;
    Ok(Grant {
        name: name.to_owned(),
        pool_guid: pool.guid.to_string(),
        guid: target.guid.to_string(),
    })
}

/// A rename or replacement never transfers a grant; a new helper resolves the name again.
async fn recheck(root: &impl Root, grant: &Grant) -> Result<(), Reason> {
    match resolve(root, &grant.name).await {
        Ok(current) if current == *grant => Ok(()),
        Ok(_) | Err(GrantError::Missing) => Err(Reason::ScopeChanged),
        Err(_) => Err(Reason::StatusFailed),
    }
}

pub(super) async fn datasets(
    root: &impl Root,
    read_only: bool,
    grant: Option<&Grant>,
    line: &[u8],
) -> Response {
    let Ok(request) = serde_json::from_slice::<DatasetRequest>(line) else {
        return refuse(read_only, Reason::BadRequest, None);
    };
    match request.op {
        DatasetOp::Scope => {
            let reason = match grant {
                Some(grant) => recheck(root, grant).await.err(),
                None => None,
            };
            Response {
                ok: reason.is_none(),
                read_only,
                reason,
                observed: None,
                scope: grant.cloned(),
                created: None,
                rows: None,
            }
        }
        DatasetOp::Snapshot {
            grant: planned,
            plan,
        } => snapshot(root, read_only, grant, &planned, &plan).await,
        DatasetOp::Property {
            grant: planned,
            plan,
        } => property(root, read_only, grant, &planned, &plan).await,
        DatasetOp::Create {
            grant: planned,
            plan,
        } => create(root, read_only, grant, &planned, &plan).await,
    }
}

/// The pool is writable and supports each value without enabling a feature or exceeding the host's record size.
async fn pool_allows<'a>(
    root: &impl Root,
    grant: &Grant,
    values: impl Iterator<Item = (Setting, &'a str)>,
) -> Result<(), Reason> {
    let Ok(features) =
        crate::discovery::pool_features(root.read(Query::PoolFeatures).await.capture(), None)
    else {
        return Err(Reason::StatusFailed);
    };
    let Some(pool) = grant
        .pool_guid
        .parse()
        .ok()
        .and_then(|g: u64| features.get(&g))
    else {
        return Err(Reason::ScopeChanged);
    };
    if pool.readonly.as_deref() != Some("off") {
        return Err(Reason::Unsupported);
    }
    for (setting, value) in values {
        // Never enable a feature to make a plan work.
        if let Some(feature) = setting.feature(value)
            && !matches!(
                pool.flags.get(feature).map(String::as_str),
                Some("enabled" | "active")
            )
        {
            return Err(Reason::Unsupported);
        }
        if setting == Setting::Recordsize
            && root
                .max_recordsize()
                .await
                .is_none_or(|max| value.parse().is_ok_and(|v: u64| v > max))
        {
            return Err(Reason::Unsupported);
        }
    }
    Ok(())
}

/// Check the parent, the name and the pool, then run one `zfs create` and read the result back.
async fn create(
    root: &impl Root,
    read_only: bool,
    grant: Option<&Grant>,
    planned: &Grant,
    plan: &Create,
) -> Response {
    let refuse = |reason| refuse(read_only, reason, None);
    if read_only {
        return refuse(Reason::ReadOnly);
    }
    let Some(grant) = grant.filter(|g| *g == planned) else {
        return refuse(Reason::NotGranted);
    };
    if !plan.well_formed() {
        return refuse(Reason::BadRequest);
    }
    if !in_subtree(&plan.parent.name, &grant.name) {
        return refuse(Reason::NotGranted);
    }
    if let Err(reason) = recheck(root, grant).await {
        return refuse(reason);
    }
    let Ok(listed) = dataset::list(root.read(Query::DatasetList).await.capture()) else {
        return refuse(Reason::StatusFailed);
    };
    let parent_ok = listed.get(&plan.parent.name).is_some_and(|p| {
        p.guid.to_string() == plan.parent.guid
            && matches!(p.kind, crate::dataset::DatasetKind::Filesystem { .. })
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
    let Ok(before) = dataset::settable(root.read(Query::Settable).await.capture()) else {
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
    let values = plan.properties.iter().map(|(s, v)| (*s, v.as_str()));
    if let Err(reason) = pool_allows(root, grant, values).await {
        return refuse(reason);
    }
    let result = root.zfs(plan.args()).await;
    let listed = dataset::list(root.read(Query::DatasetList).await.capture());
    let settable = dataset::settable(root.read(Query::Settable).await.capture());
    let verified = match (&listed, &settable) {
        (Ok(listed), Ok(settable)) if plan.verified(listed, settable) => match plan.volume {
            None => true,
            Some(v) => {
                let reading = root.read(Query::VolumeBlockSize(plan.name.clone())).await;
                dataset::volume_block_size(reading.capture(), &plan.name, listed[&plan.name].guid)
                    == Ok(v.block_size.unwrap_or(DEFAULT_VOLBLOCKSIZE))
            }
        },
        _ => false,
    };
    let reason = match result {
        Run::Error(_) => Some(Reason::CommandFailed),
        Run::Success { .. } if verified => None,
        Run::Success { .. } => Some(Reason::Unverified),
    };
    Response {
        ok: reason.is_none(),
        read_only,
        reason,
        observed: None,
        scope: None,
        created: None,
        rows: None,
    }
}

/// Check the plan's rows, the dataset type and the pool, then run one `zfs set` or `zfs inherit`.
async fn property(
    root: &impl Root,
    read_only: bool,
    grant: Option<&Grant>,
    planned: &Grant,
    plan: &PropertyChange,
) -> Response {
    let refuse = |reason| refuse(read_only, reason, None);
    if read_only {
        return refuse(Reason::ReadOnly);
    }
    let Some(grant) = grant.filter(|g| *g == planned) else {
        return refuse(Reason::NotGranted);
    };
    if !plan.well_formed() {
        return refuse(Reason::BadRequest);
    }
    if !in_subtree(&plan.dataset, &grant.name) {
        return refuse(Reason::NotGranted);
    }
    if let Err(reason) = recheck(root, grant).await {
        return refuse(reason);
    }
    let Ok(settable) = dataset::settable(root.read(Query::Settable).await.capture()) else {
        return refuse(Reason::StatusFailed);
    };
    // Any change to an ancestor, the dataset or a descendant, even of the source alone.
    if property_rows(&settable, &plan.dataset, plan.setting).as_ref() != Some(&plan.rows) {
        return refuse(Reason::Stale);
    }
    if plan.ambiguous() {
        return refuse(Reason::Unsupported);
    }
    if !plan.changes() {
        return refuse(Reason::NotAllowed);
    }
    let values = plan.value.iter().map(|v| (plan.setting, v.as_str()));
    if let Err(reason) = pool_allows(root, grant, values).await {
        return refuse(reason);
    }
    let result = root.zfs(plan.args()).await;
    let after = dataset::settable(root.read(Query::Settable).await.capture())
        .ok()
        .and_then(|now| property_rows(&now, &plan.dataset, plan.setting));
    let reason = match (&result, &after) {
        (Run::Error(_), _) => Some(Reason::CommandFailed),
        (Run::Success { .. }, Some(rows)) if plan.verified(rows) => None,
        (Run::Success { .. }, _) => Some(Reason::Unverified),
    };
    Response {
        ok: reason.is_none(),
        read_only,
        reason,
        observed: None,
        scope: None,
        created: None,
        rows: after,
    }
}

/// Check the plan against a fresh root reading, then run one `zfs snapshot`.
async fn snapshot(
    root: &impl Root,
    read_only: bool,
    grant: Option<&Grant>,
    planned: &Grant,
    plan: &Snapshot,
) -> Response {
    let refuse = |reason| refuse(read_only, reason, None);
    if read_only {
        return refuse(Reason::ReadOnly);
    }
    // A plan made under another helper never runs, even on a dataset this one covers.
    let Some(grant) = grant.filter(|g| *g == planned) else {
        return refuse(Reason::NotGranted);
    };
    if !plan.well_formed() {
        return refuse(Reason::BadRequest);
    }
    if !in_subtree(&plan.dataset, &grant.name) {
        return refuse(Reason::NotGranted);
    }
    if let Err(reason) = recheck(root, grant).await {
        return refuse(reason);
    }
    let Ok(listed) = dataset::list(root.read(Query::DatasetList).await.capture()) else {
        return refuse(Reason::StatusFailed);
    };
    // A new, missing, renamed or replaced descendant changes the targets.
    let current = crate::change::snapshot_targets(&listed, &plan.dataset, plan.recursive);
    if current.as_ref() != Some(&plan.targets) {
        return refuse(Reason::Stale);
    }
    let query = if plan.recursive {
        Query::SnapshotTree(plan.dataset.clone())
    } else {
        Query::Snapshots(plan.dataset.clone())
    };
    let read = |run: Run| dataset::snapshots(run.capture(), &plan.dataset, plan.recursive);
    let Ok(existing) = read(root.read(query.clone()).await) else {
        return refuse(Reason::StatusFailed);
    };
    let names = plan.names();
    if names.iter().any(|n| existing.contains_key(n)) {
        return refuse(Reason::Exists);
    }
    let result = root.zfs(plan.args()).await;
    let after = read(root.read(query).await).ok();
    let created = after.map(|after| {
        names
            .iter()
            .filter_map(|n| {
                let at = after.get(n)?.duration_since(std::time::UNIX_EPOCH).ok()?;
                Some((n.clone(), at.as_secs()))
            })
            .collect::<BTreeMap<_, _>>()
    });
    let reason = match (&result, &created) {
        (Run::Error(_), _) => Some(Reason::CommandFailed),
        (Run::Success { .. }, Some(found)) if found.len() == names.len() => None,
        (Run::Success { .. }, _) => Some(Reason::Unverified),
    };
    Response {
        ok: reason.is_none(),
        read_only,
        reason,
        observed: None,
        scope: None,
        created,
        rows: None,
    }
}
