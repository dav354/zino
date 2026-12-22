//! Dataset operations under the explicit `--datasets` grant (ADR 0023).

use std::collections::BTreeMap;
use std::time::Instant;

use super::{DatasetOp, DatasetRequest, Grant, Payload, Reason, Response, Root};
use crate::change::{
    CloneBlocked, CloneSnapshot, Create, DEFAULT_VOLBLOCKSIZE, Destructive, DestructiveBlocked,
    Passphrase, PropertyChange, Setting, Snapshot, in_subtree, property_rows,
};
use crate::dataset::{self, DatasetName, valid_name};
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
pub(super) async fn recheck(root: &impl Root, grant: &Grant) -> Result<(), Reason> {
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
    request: DatasetRequest,
    deadline: Instant,
    connected: impl Fn() -> bool + Send + Sync,
) -> Response {
    let Some(planned) = request.grant.as_ref() else {
        // Only scope goes without a grant; the socket refused anything else.
        let reason = match grant {
            Some(grant) => recheck(root, grant).await.err(),
            None => None,
        };
        return Response::answer(reason, Payload::Scope(grant.cloned()));
    };
    let (name, valid): (&str, bool) = match &request.op {
        DatasetOp::Scope => return Response::refused(Reason::BadRequest),
        DatasetOp::Snapshot(plan) => (&plan.dataset, plan.well_formed()),
        DatasetOp::Property(plan) => (&plan.dataset, plan.well_formed()),
        DatasetOp::Create { plan, passphrase } => (
            &plan.parent.name,
            plan.well_formed() && valid_secret(plan.encrypted, passphrase.as_ref()),
        ),
        DatasetOp::Key { plan, passphrase } => (
            &plan.name,
            plan.supported() && valid_secret(plan.needs_passphrase(), passphrase.as_ref()),
        ),
        DatasetOp::Clone(plan) => (&plan.source.name, plan.well_formed()),
        DatasetOp::Destructive(plan) => (&plan.dataset.name, plan.well_formed()),
        DatasetOp::RestorePreview(input) => {
            let names = input.names();
            (names.as_ref().map_or("", |n| n.dataset), names.is_some())
        }
        DatasetOp::Restore(plan) => {
            let names = plan.input.names();
            (
                names.as_ref().map_or("", |n| n.dataset),
                names.is_some() && plan.file.supported(),
            )
        }
        DatasetOp::Compare(input) => {
            let name = input.dataset();
            (name.unwrap_or_default(), name.is_some())
        }
    };
    if let Err(reason) = authorize(root, read_only, grant, planned, name, valid).await {
        return Response::refused(reason);
    }
    match &request.op {
        DatasetOp::Snapshot(plan) => snapshot(root, plan).await,
        DatasetOp::Property(plan) => property(root, planned, plan).await,
        DatasetOp::Create { plan, passphrase } => {
            create(root, planned, plan, passphrase.as_ref(), connected).await
        }
        DatasetOp::Key { plan, passphrase } => {
            if !plan.in_grant(&planned.name) {
                return Response::refused(Reason::NotGranted);
            }
            if let Err(reason) = pool_allows(root, planned, std::iter::empty(), &[]).await {
                return Response::refused(reason);
            }
            super::keys::apply(root, planned, plan, passphrase.as_ref(), connected).await
        }
        DatasetOp::Clone(plan) => clone_snapshot(root, planned, plan).await,
        DatasetOp::Destructive(plan) => destructive(root, planned, plan).await,
        DatasetOp::Compare(input) => super::compare::compare(root, input).await,
        DatasetOp::RestorePreview(input) => {
            if let Err(reason) = pool_allows(root, planned, std::iter::empty(), &[]).await {
                return Response::refused(reason);
            }
            super::restore::preview(root, input).await
        }
        DatasetOp::Restore(plan) => {
            if let Err(reason) = pool_allows(root, planned, std::iter::empty(), &[]).await {
                return Response::refused(reason);
            }
            super::restore::restore(root, planned, plan, deadline, connected).await
        }
        DatasetOp::Scope => unreachable!("scope returned above"),
    }
}

fn valid_secret(required: bool, passphrase: Option<&Passphrase>) -> bool {
    match passphrase {
        None => !required,
        Some(secret) => required && secret.valid(),
    }
}

async fn authorize(
    root: &impl Root,
    read_only: bool,
    active: Option<&Grant>,
    planned: &Grant,
    name: &str,
    valid: bool,
) -> Result<(), Reason> {
    if read_only {
        return Err(Reason::ReadOnly);
    }
    if active != Some(planned) {
        return Err(Reason::NotGranted);
    }
    let dataset = DatasetName::parse(name)
        .filter(|_| valid)
        .ok_or(Reason::BadRequest)?;
    if !dataset.within(&planned.name) {
        return Err(Reason::NotGranted);
    }
    recheck(root, planned).await
}

/// The pool is writable and supports each value without enabling a feature or exceeding the host's record size.
async fn pool_allows<'a>(
    root: &impl Root,
    grant: &Grant,
    values: impl Iterator<Item = (Setting, &'a str)>,
    features_required: &[&str],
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
    let enabled = |feature| {
        matches!(
            pool.flags.get(feature).map(String::as_str),
            Some("enabled" | "active")
        )
    };
    if !features_required.iter().copied().all(enabled) {
        return Err(Reason::Unsupported);
    }
    for (setting, value) in values {
        if setting
            .feature(value)
            .is_some_and(|feature| !enabled(feature))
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
    grant: &Grant,
    plan: &Create,
    passphrase: Option<&Passphrase>,
    connected: impl Fn() -> bool,
) -> Response {
    let refuse = Response::refused;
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
    let encryption: &[&str] = if plan.encrypted {
        &[crate::change::ENCRYPTION_FEATURE]
    } else {
        &[]
    };
    if let Err(reason) = pool_allows(root, grant, values, encryption).await {
        return refuse(reason);
    }
    let success = if plan.encrypted {
        if !connected() {
            return refuse(Reason::NotAllowed);
        }
        root.zfs_key(plan.args(), passphrase).await
    } else {
        matches!(root.zfs(plan.args()).await, Run::Success { .. })
    };
    let listed = dataset::list(root.read(Query::DatasetList).await.capture());
    let settable = dataset::settable(root.read(Query::Settable).await.capture());
    let verified = match (&listed, &settable) {
        (Ok(listed), Ok(settable)) if plan.verified(listed, settable) => match plan.volume {
            None if plan.encrypted => {
                let pool = plan.name.split('/').next().unwrap_or(&plan.name);
                let reading = root.read(Query::Keys(pool.into())).await;
                dataset::keys(reading.capture(), pool).is_ok_and(|keys| {
                    keys.get(&plan.name).is_some_and(|key| {
                        key.guid == listed[&plan.name].guid
                            && key.root == plan.name
                            && key.status == "available"
                            && key.format == "passphrase"
                            && key.location == "prompt"
                    })
                })
            }
            None => true,
            Some(v) => {
                let reading = root.read(Query::VolumeBlockSize(plan.name.clone())).await;
                dataset::volume_block_size(reading.capture(), &plan.name, listed[&plan.name].guid)
                    == Ok(v.block_size.unwrap_or(DEFAULT_VOLBLOCKSIZE))
            }
        },
        _ => false,
    };
    let reason = if !success {
        Some(Reason::CommandFailed)
    } else if !verified {
        Some(Reason::Unverified)
    } else {
        None
    };
    Response::answer(reason, Payload::None)
}

async fn destructive(root: &impl Root, grant: &Grant, plan: &Destructive) -> Response {
    let deny = Response::refused;
    if let Err(reason) = pool_allows(root, grant, std::iter::empty(), &[]).await {
        return deny(reason);
    }
    let inspected = plan
        .action
        .inspect(|query| root.read(query), &grant.name)
        .await;
    match inspected {
        Ok(current) if &current == plan => (),
        Err(DestructiveBlocked::Read(..)) => return deny(Reason::StatusFailed),
        _ => return deny(Reason::Stale),
    }
    let result = root.zfs(plan.args()).await;
    let verified = plan.verified(|query| root.read(query)).await;
    let reason = match result {
        Run::Error(_) => Some(Reason::CommandFailed),
        Run::Success { .. } if !verified => Some(Reason::Unverified),
        Run::Success { .. } => None,
    };
    Response::answer(reason, Payload::None)
}

async fn clone_snapshot(root: &impl Root, grant: &Grant, plan: &CloneSnapshot) -> Response {
    let deny = Response::refused;
    if !in_subtree(&plan.parent.name, &grant.name) {
        return deny(Reason::NotGranted);
    }
    if let Err(reason) = pool_allows(root, grant, std::iter::empty(), &[]).await {
        return deny(reason);
    }
    match CloneSnapshot::inspect(|query| root.read(query), &plan.snapshot.name, &plan.name).await {
        Ok(current) if &current == plan => (),
        Err(CloneBlocked::Read(..)) => return deny(Reason::StatusFailed),
        Err(CloneBlocked::Occupied) => return deny(Reason::Exists),
        _ => return deny(Reason::Stale),
    }
    let run = root.zfs(plan.args()).await;
    let verified = plan.verified(|query| root.read(query)).await;
    let reason = match run {
        Run::Error(_) => Some(Reason::CommandFailed),
        Run::Success { .. } if !verified => Some(Reason::Unverified),
        Run::Success { .. } => None,
    };
    Response::answer(reason, Payload::None)
}

/// Check the plan's rows, the dataset type and the pool, then run one `zfs set` or `zfs inherit`.
async fn property(root: &impl Root, grant: &Grant, plan: &PropertyChange) -> Response {
    let refuse = Response::refused;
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
    let values = plan.action.value().into_iter().map(|v| (plan.setting, v));
    if let Err(reason) = pool_allows(root, grant, values, &[]).await {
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
    Response::answer(reason, after.map_or(Payload::None, Payload::Rows))
}

/// Check the plan against a fresh root reading, then run one `zfs snapshot`.
async fn snapshot(root: &impl Root, plan: &Snapshot) -> Response {
    let refuse = Response::refused;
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
    Response::answer(reason, created.map_or(Payload::None, Payload::Created))
}
