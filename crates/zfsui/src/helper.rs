//! The foreground write helper (ADR 0022).
//!
//! Started with `sudo`, it serves one account over `/run/zfsui/<uid>.sock`.
//! Every connection carries one JSON request and gets one JSON response. The
//! helper validates the pool and the expected state against its own root
//! reading and runs a fixed `zpool` argument vector; nothing else.

use std::future::Future;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

use crate::host::{self, OpenZfs, Query, Run, Runner};
use crate::maintenance::{Observed, Op, observe, valid_pool_name};

pub const SOCKET_DIR: &str = "/run/zfsui";
pub const VERSION: u32 = 1;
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
}

/// Native access as root. The live implementation is [`System`].
pub trait Root: Send + Sync + 'static {
    fn status(&self) -> impl Future<Output = Run> + Send;
    fn zpool(&self, args: Vec<String>) -> impl Future<Output = Run> + Send;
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
}

fn refuse(read_only: bool, reason: Reason, observed: Option<Observed>) -> Response {
    Response {
        ok: false,
        read_only,
        reason: Some(reason),
        observed,
    }
}

/// Validate one request and run at most one command.
pub async fn handle(root: &impl Root, read_only: bool, line: &[u8]) -> Response {
    let Ok(request) = serde_json::from_slice::<Request>(line) else {
        return refuse(read_only, Reason::BadRequest, None);
    };
    if request.version != VERSION {
        return refuse(read_only, Reason::UnsupportedVersion, None);
    }
    if request.op == "hello" {
        if request.pool.is_some() || request.guid.is_some() || request.expect.is_some() {
            return refuse(read_only, Reason::BadRequest, None);
        }
        return Response {
            ok: true,
            read_only,
            reason: None,
            observed: None,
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
            let response = handle(root, listen.read_only, &line).await;
            let op = serde_json::from_slice::<Request>(&line)
                .map(|r| {
                    let op = match r.op.as_str() {
                        "hello" => "hello",
                        name => Op::parse(name).map_or("?", Op::name),
                    };
                    let pool = r
                        .pool
                        .as_deref()
                        .filter(|name| valid_pool_name(name))
                        .unwrap_or("?");
                    format!("op={op} pool={pool}")
                })
                .unwrap_or_else(|_| "op=?".into());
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

/// Why `serve` could not get an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreachable {
    /// No helper listens for this account.
    NotRunning,
    /// The helper did not answer in time or answered nonsense.
    NoAnswer,
}

/// Send one request to the helper at `socket`.
pub async fn call(socket: &Path, request: &Request) -> Result<Response, Unreachable> {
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
