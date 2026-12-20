//! The foreground write helper (ADR 0022).
//!
//! Started with `sudo`, it serves one account over `/run/zfsui/<uid>.sock`.
//! Every connection carries one JSON request and gets one JSON response. The
//! helper validates the pool and the expected state against its own root
//! reading and runs a fixed `zpool` argument vector; nothing else.
//!
//! Version 1 carries scrub and TRIM. Version 2 carries dataset operations,
//! available only with an explicit `--datasets` subtree (ADR 0023).

use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

use crate::change::{PropertyChange, Row, Snapshot, in_subtree, property_rows};
use crate::dataset::{self, valid_name};
use crate::host::{self, OpenZfs, Query, Run, Runner};
use crate::maintenance::{Observed, Op, observe, valid_pool_name};
use crate::zpool::parse_pools;

pub const SOCKET_DIR: &str = "/run/zfsui";
pub const VERSION: u32 = 1;
pub const DATASET_VERSION: u32 = 2;
const MAX_REQUEST: u64 = 4096;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Longer than one `zpool` command plus two status readings.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(40);

/// The socket that serves `uid`.
pub fn socket_path(uid: u32) -> PathBuf {
    Path::new(SOCKET_DIR).join(format!("{uid}.sock"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u32,
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<Observed>,
}

impl Request {
    pub fn hello() -> Self {
        Self {
            version: VERSION,
            op: "hello".into(),
            pool: None,
            guid: None,
            expect: None,
        }
    }

    pub fn apply(op: Op, pool: &str, expect: Observed) -> Self {
        Self {
            version: VERSION,
            op: op.name().into(),
            pool: Some(pool.into()),
            guid: Some(expect.guid.clone()),
            expect: Some(expect),
        }
    }
}

/// A dataset request. Each operation names its own fields; nothing else is accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatasetRequest {
    pub version: u32,
    pub op: DatasetOp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DatasetOp {
    /// Which subtree this helper may change, checked against a fresh reading.
    Scope,
    /// Create the listed snapshots under the grant the plan was made with.
    Snapshot { grant: Grant, plan: Snapshot },
    /// Set or inherit one property under the grant the plan was made with.
    Property { grant: Grant, plan: PropertyChange },
}

impl DatasetRequest {
    pub fn scope() -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Scope,
        }
    }

    pub fn snapshot(grant: Grant, plan: Snapshot) -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Snapshot { grant, plan },
        }
    }

    pub fn property(grant: Grant, plan: PropertyChange) -> Self {
        Self {
            version: DATASET_VERSION,
            op: DatasetOp::Property { grant, plan },
        }
    }
}

/// Whether `request` fits the helper's request limit, including the newline.
pub fn fits(request: &impl Serialize) -> bool {
    serde_json::to_vec(request).is_ok_and(|body| body.len() < MAX_REQUEST as usize)
}

/// The subtree `--datasets` grants, bound to the identities read at startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub name: String,
    pub pool_guid: String,
    pub guid: String,
}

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

/// Fixed refusal reasons; never raw command output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    WrongPeer,
    BadRequest,
    UnsupportedVersion,
    UnknownOperation,
    ReadOnly,
    InvalidPool,
    UnknownPool,
    IdentityChanged,
    Stale,
    NotAllowed,
    StatusFailed,
    CommandFailed,
    /// The granted root was renamed, replaced or removed.
    ScopeChanged,
    /// This helper has no grant, another grant, or the target is outside it.
    NotGranted,
    /// A snapshot with this name already exists on a target.
    Exists,
    /// The command succeeded but the result could not be read back.
    Unverified,
    /// The pool, dataset type, a feature or a source does not support this value.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub ok: bool,
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    /// The state after the command, or the one that refused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<Observed>,
    /// The dataset grant, answered to `scope` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Grant>,
    /// Planned snapshots found afterwards, with native creation time in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<BTreeMap<String, u64>>,
    /// The property's rows after a change, as the helper read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<Row>>,
}

/// Native access as root. The live implementation is [`System`].
pub trait Root: Send + Sync + 'static {
    fn status(&self) -> impl Future<Output = Run> + Send;
    fn zpool(&self, args: Vec<String>) -> impl Future<Output = Run> + Send;
    fn zfs(&self, args: Vec<String>) -> impl Future<Output = Run> + Send;
    /// One of the fixed read queries, as root.
    fn read(&self, query: Query) -> impl Future<Output = Run> + Send;
    /// The host's largest record size in bytes.
    fn max_recordsize(&self) -> impl Future<Output = Option<u64>> + Send;
}

/// Fixed absolute paths, a cleared environment and the usual limits.
pub struct System;

impl Root for System {
    async fn status(&self) -> Run {
        OpenZfs.run(Query::TaskStatus).await
    }

    async fn zpool(&self, args: Vec<String>) -> Run {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        host::run(
            Path::new(host::ZPOOL),
            &args,
            host::MAX_OUTPUT,
            host::TIMEOUT,
        )
        .await
    }

    async fn zfs(&self, args: Vec<String>) -> Run {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        host::run(Path::new(host::ZFS), &args, host::MAX_OUTPUT, host::TIMEOUT).await
    }

    async fn read(&self, query: Query) -> Run {
        OpenZfs.run(query).await
    }

    async fn max_recordsize(&self) -> Option<u64> {
        // A sysfs read does not block.
        let text = std::fs::read_to_string(host::MAX_RECORDSIZE).ok()?;
        text.strip_suffix('\n')?.parse().ok()
    }
}

fn refuse(read_only: bool, reason: Reason, observed: Option<Observed>) -> Response {
    Response {
        ok: false,
        read_only,
        reason: Some(reason),
        observed,
        scope: None,
        created: None,
        rows: None,
    }
}

/// Only the version decides which request type to accept.
#[derive(Deserialize)]
struct Envelope {
    version: u32,
}

/// Validate one request and run at most one command.
pub async fn handle(
    root: &impl Root,
    read_only: bool,
    grant: Option<&Grant>,
    line: &[u8],
) -> Response {
    match serde_json::from_slice::<Envelope>(line).map(|e| e.version) {
        Ok(VERSION) => maintain(root, read_only, line).await,
        Ok(DATASET_VERSION) => datasets(root, read_only, grant, line).await,
        Ok(_) => refuse(read_only, Reason::UnsupportedVersion, None),
        Err(_) => refuse(read_only, Reason::BadRequest, None),
    }
}

async fn datasets(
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
    let Ok(features) =
        crate::discovery::pool_features(root.read(Query::PoolFeatures).await.capture(), None)
    else {
        return refuse(Reason::StatusFailed);
    };
    let Some(pool) = grant
        .pool_guid
        .parse()
        .ok()
        .and_then(|g: u64| features.get(&g))
    else {
        return refuse(Reason::ScopeChanged);
    };
    if pool.readonly.as_deref() != Some("off") {
        return refuse(Reason::Unsupported);
    }
    if let Some(value) = &plan.value {
        // Never enable a feature to make a plan work.
        if let Some(feature) = plan.setting.feature(value)
            && pool.flags.get(feature).is_none_or(|f| f == "disabled")
        {
            return refuse(Reason::Unsupported);
        }
        if plan.setting == crate::change::Setting::Recordsize
            && root
                .max_recordsize()
                .await
                .is_none_or(|max| value.parse().is_ok_and(|v: u64| v > max))
        {
            return refuse(Reason::Unsupported);
        }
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

async fn maintain(root: &impl Root, read_only: bool, line: &[u8]) -> Response {
    let Ok(request) = serde_json::from_slice::<Request>(line) else {
        return refuse(read_only, Reason::BadRequest, None);
    };
    if request.op == "hello" {
        if request.pool.is_some() || request.guid.is_some() || request.expect.is_some() {
            return refuse(read_only, Reason::BadRequest, None);
        }
        return Response {
            ok: true,
            read_only,
            reason: None,
            observed: None,
            scope: None,
            created: None,
            rows: None,
        };
    }
    let Some(op) = Op::parse(&request.op) else {
        return refuse(read_only, Reason::UnknownOperation, None);
    };
    if read_only {
        return refuse(read_only, Reason::ReadOnly, None);
    }
    let (Some(pool), Some(guid), Some(expect)) = (request.pool, request.guid, request.expect)
    else {
        return refuse(read_only, Reason::BadRequest, None);
    };
    if !valid_pool_name(&pool) {
        return refuse(read_only, Reason::InvalidPool, None);
    }
    let status = root.status().await;
    let observed = match observe(status.capture(), &pool) {
        Ok(Some(observed)) => observed,
        Ok(None) => return refuse(read_only, Reason::UnknownPool, None),
        Err(_) => return refuse(read_only, Reason::StatusFailed, None),
    };
    if observed.guid != guid || expect.guid != guid {
        return refuse(read_only, Reason::IdentityChanged, Some(observed));
    }
    if observed != expect {
        return refuse(read_only, Reason::Stale, Some(observed));
    }
    if !op.allowed(&observed) {
        return refuse(read_only, Reason::NotAllowed, Some(observed));
    }
    let result = root.zpool(op.args(&pool)).await;
    let after = observe(root.status().await.capture(), &pool).ok().flatten();
    match result {
        Run::Success { .. } => Response {
            ok: true,
            read_only,
            reason: None,
            observed: after,
            scope: None,
            created: None,
            rows: None,
        },
        Run::Error(_) => refuse(read_only, Reason::CommandFailed, after),
    }
}

/// Why the helper cannot serve.
#[derive(Debug)]
pub enum StartError {
    /// The socket directory is not a real directory owned by `owner`.
    UnsafeDirectory,
    /// Another helper answers on the socket.
    AlreadyRunning,
    Io(io::Error),
}

impl From<io::Error> for StartError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Where and for whom to listen. Tests use their own directory and owner.
pub struct Listen {
    pub socket: PathBuf,
    /// The account that may connect.
    pub operator: u32,
    /// Who must own the socket directory: root in production.
    pub directory_owner: u32,
    pub read_only: bool,
    /// The subtree `--datasets` granted at startup.
    pub datasets: Option<Grant>,
}

/// Create the socket for the operator only; refuse an unsafe directory.
pub fn bind(listen: &Listen) -> Result<UnixListener, StartError> {
    let dir = listen.socket.parent().ok_or(StartError::UnsafeDirectory)?;
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            let writable_by_others = meta.mode() & 0o022 != 0;
            if !meta.is_dir() || meta.uid() != listen.directory_owner || writable_by_others {
                return Err(StartError::UnsafeDirectory);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))?;
        }
        Err(e) => return Err(e.into()),
    }
    if std::fs::symlink_metadata(&listen.socket).is_ok() {
        if std::os::unix::net::UnixStream::connect(&listen.socket).is_ok() {
            return Err(StartError::AlreadyRunning);
        }
        std::fs::remove_file(&listen.socket)?;
    }
    let listener = UnixListener::bind(&listen.socket)?;
    // The peer check below also covers the moment before these take effect.
    std::os::unix::fs::chown(&listen.socket, Some(listen.operator), None)?;
    std::fs::set_permissions(&listen.socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Answer requests one at a time until `stop`, then remove the socket.
pub async fn serve(
    root: &impl Root,
    listen: &Listen,
    listener: UnixListener,
    stop: impl Future<Output = ()>,
    mut log: impl FnMut(String),
) {
    let mut stop = std::pin::pin!(stop);
    loop {
        let stream = tokio::select! {
            () = &mut stop => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(_) => continue,
            },
        };
        if let Some(line) = answer(root, listen, stream).await {
            log(line);
        }
    }
    let _ = std::fs::remove_file(&listen.socket);
}

/// Check the peer, answer one request and return the log entry.
pub async fn answer(root: &impl Root, listen: &Listen, stream: UnixStream) -> Option<String> {
    let peer = stream.peer_cred().ok().map(|c| c.uid());
    let (read, mut write) = stream.into_split();
    let (response, entry) = if peer != Some(listen.operator) {
        let peer = peer.map_or("unknown".into(), |uid| uid.to_string());
        (
            refuse(listen.read_only, Reason::WrongPeer, None),
            format!("refused peer uid={peer}"),
        )
    } else {
        let mut line = Vec::new();
        let mut reader = BufReader::new(read.take(MAX_REQUEST));
        let read = tokio::time::timeout(REQUEST_TIMEOUT, reader.read_until(b'\n', &mut line)).await;
        if !matches!(read, Ok(Ok(_))) || !line.ends_with(b"\n") {
            (
                refuse(listen.read_only, Reason::BadRequest, None),
                "refused unreadable request".into(),
            )
        } else {
            let response = handle(root, listen.read_only, listen.datasets.as_ref(), &line).await;
            let op = describe(&line);
            let result = match response.reason {
                None => "done".to_owned(),
                Some(reason) => serde_json::to_value(reason)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
            };
            (
                response,
                format!("uid={} {op} result={result}", listen.operator),
            )
        }
    };
    let mut body = serde_json::to_vec(&response).ok()?;
    body.push(b'\n');
    let _ = write.write_all(&body).await;
    Some(entry)
}

/// A log label built only from validated names, never from raw input.
fn describe(line: &[u8]) -> String {
    let version = serde_json::from_slice::<Envelope>(line)
        .ok()
        .map(|e| e.version);
    if let (Some(VERSION), Ok(r)) = (version, serde_json::from_slice::<Request>(line)) {
        let op = match r.op.as_str() {
            "hello" => "hello",
            name => Op::parse(name).map_or("?", Op::name),
        };
        let pool = r
            .pool
            .as_deref()
            .filter(|name| valid_pool_name(name))
            .unwrap_or("?");
        return format!("op={op} pool={pool}");
    }
    match (version, serde_json::from_slice::<DatasetRequest>(line)) {
        (Some(DATASET_VERSION), Ok(r)) => match r.op {
            DatasetOp::Scope => "op=dataset.scope".into(),
            DatasetOp::Snapshot { plan, .. } => {
                let dataset = Some(plan.dataset.as_str())
                    .filter(|name| valid_name(name))
                    .unwrap_or("?");
                format!(
                    "op=dataset.snapshot dataset={dataset} targets={}",
                    plan.targets.len()
                )
            }
            DatasetOp::Property { plan, .. } => {
                let dataset = Some(plan.dataset.as_str())
                    .filter(|name| valid_name(name))
                    .unwrap_or("?");
                let action = if plan.value.is_some() {
                    "set"
                } else {
                    "inherit"
                };
                format!(
                    "op=dataset.{action} dataset={dataset} property={}",
                    plan.setting.name()
                )
            }
        },
        _ => "op=?".into(),
    }
}

/// Why `serve` could not get an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreachable {
    /// No helper listens for this account.
    NotRunning,
    /// The helper did not answer in time or answered nonsense.
    NoAnswer,
}

/// Send one request to the helper at `socket`.
pub async fn call(socket: &Path, request: &impl Serialize) -> Result<Response, Unreachable> {
    let work = async {
        let mut stream = UnixStream::connect(socket)
            .await
            .map_err(|_| Unreachable::NotRunning)?;
        let mut body = serde_json::to_vec(request).map_err(|_| Unreachable::NoAnswer)?;
        body.push(b'\n');
        stream
            .write_all(&body)
            .await
            .map_err(|_| Unreachable::NoAnswer)?;
        let mut answer = Vec::new();
        BufReader::new(stream.take(MAX_REQUEST * 4))
            .read_until(b'\n', &mut answer)
            .await
            .map_err(|_| Unreachable::NoAnswer)?;
        serde_json::from_slice(&answer).map_err(|_| Unreachable::NoAnswer)
    };
    tokio::time::timeout(CLIENT_TIMEOUT, work)
        .await
        .unwrap_or(Err(Unreachable::NoAnswer))
}
