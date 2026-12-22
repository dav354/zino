//! Run the fixed, read-only OpenZFS queries with bounded time and output.
//!
//! Callers choose a [`Query`], never an argument vector. Targeted queries use
//! inventory names after `--`. Failures stay distinct from empty results (ADR 0012).

use std::future::Future;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::PoolSummary;
use crate::zpool::{Capture, ReadError, parse_pools};

pub const TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_OUTPUT: usize = 4 << 20;
pub const ZPOOL: &str = "/usr/sbin/zpool";
pub const ZFS: &str = "/usr/sbin/zfs";
const SYSTEMCTL: &str = "/usr/bin/systemctl";
const JOURNALCTL: &str = "/usr/bin/journalctl";
const JOURNAL_FIELDS: &str = "--output-fields=MESSAGE,UNIT,MESSAGE_ID,_UID,_PID";
const DATASET_COLUMNS: &str = "name,guid,type,used,available,referenced,mounted,mountpoint,volsize";
const DATASET_PROPERTIES: &str = "guid,compression,quota,encryption,keystatus";
const DEPENDENCIES: &str = "guid,origin,clones,userrefs,usedbysnapshots,encryptionroot";
const SETTABLE: &str = "guid,compression,atime,recordsize,quota,reservation";
/// Read by the helper before a large record size; not a [`Query`].
pub const MAX_RECORDSIZE: &str = "/sys/module/zfs/parameters/zfs_max_recordsize";

/// The complete set of host queries the explorer may run.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Query {
    Version,
    PoolList,
    PoolStatus,
    PoolFeatures,
    DatasetList,
    DatasetProperties,
    /// Key roots, members and mount policy for one pool.
    Keys(String),
    VolumeBlockSize(String),
    /// A clone's origin, bound to its GUID.
    Origin(String),
    /// The properties a reviewed change may set, with their sources.
    Settable,
    /// Origin, encryption root and snapshot space of a dataset; clones and holds of its snapshots.
    Dependencies(String),
    /// Snapshots of exactly this dataset.
    Snapshots(String),
    /// Snapshots of this dataset and every descendant.
    SnapshotTree(String),
    /// Snapshot identities, ordering, holds, clones and deferred deletion.
    SnapshotState {
        anchor: String,
        recursive: bool,
    },
    Bookmarks(String),
    /// A native comparison of validated snapshot names in the granted filesystem.
    Diff {
        from: String,
        to: Option<String>,
    },
    /// The fixed dry run of a typed destroy intent; never a write.
    DestroyPreview {
        target: String,
        recursive: bool,
    },
    /// Scan and TRIM progress with exact byte counts (ADR 0016).
    TaskStatus,
    /// Active scrub and TRIM units, to attribute their work.
    TaskUnits,
    /// ZED's event lines in the system journal.
    ZedHistory,
    /// systemd's messages about the scrub and TRIM units.
    UnitHistory,
}

impl Query {
    pub fn program(&self) -> &'static str {
        match self {
            Self::PoolList | Self::PoolStatus | Self::PoolFeatures | Self::TaskStatus => ZPOOL,
            Self::Version
            | Self::DatasetList
            | Self::DatasetProperties
            | Self::Keys(_)
            | Self::VolumeBlockSize(_)
            | Self::Origin(_)
            | Self::Settable
            | Self::Dependencies(_)
            | Self::Snapshots(_)
            | Self::SnapshotTree(_)
            | Self::SnapshotState { .. }
            | Self::Bookmarks(_)
            | Self::Diff { .. }
            | Self::DestroyPreview { .. } => ZFS,
            Self::TaskUnits => SYSTEMCTL,
            Self::ZedHistory | Self::UnitHistory => JOURNALCTL,
        }
    }

    pub fn args(&self) -> Vec<&str> {
        let fixed: &[&str] = match self {
            Self::Version => &["version"],
            Self::PoolList => &["list", "-jp", "-o", "name,guid,health,size,allocated,free"],
            Self::PoolStatus => &["status", "-j"],
            Self::PoolFeatures => &["get", "-j", "all"],
            Self::DatasetList => &[
                "list",
                "-jp",
                "-t",
                "filesystem,volume",
                "-o",
                DATASET_COLUMNS,
            ],
            Self::DatasetProperties => {
                &["get", "-jp", "-t", "filesystem,volume", DATASET_PROPERTIES]
            }
            Self::Keys(pool) => {
                return vec![
                    "get",
                    "-jp",
                    "-r",
                    "-t",
                    "filesystem,volume",
                    "guid,encryptionroot,keystatus,keyformat,keylocation,mounted,mountpoint,canmount,sharenfs,sharesmb",
                    "--",
                    pool,
                ];
            }
            Self::VolumeBlockSize(name) => {
                return vec!["get", "-jp", "guid,volblocksize", "--", name];
            }
            Self::Origin(name) => return vec!["get", "-jp", "guid,origin", "--", name],
            Self::Settable => &["get", "-jp", "-t", "filesystem,volume", SETTABLE],
            Self::Dependencies(name) => {
                return vec![
                    "get",
                    "-jp",
                    "-t",
                    "filesystem,volume,snapshot",
                    "-d",
                    "1",
                    DEPENDENCIES,
                    "--",
                    name,
                ];
            }
            Self::Snapshots(name) | Self::SnapshotTree(name) => {
                let depth: &[&str] = match self {
                    Self::Snapshots(_) => &["-d", "1"],
                    _ => &["-r"],
                };
                let mut args = vec!["list", "-jp", "-t", "snapshot", "-o", "name,guid,creation"];
                args.extend(depth);
                args.extend(["--", name]);
                return args;
            }
            Self::SnapshotState { anchor, recursive } => {
                let mut args = vec![
                    "list",
                    "-jp",
                    "-t",
                    "snapshot",
                    "-o",
                    "guid,clones,userrefs,defer_destroy",
                ];
                if *recursive {
                    args.push("-r");
                } else if !anchor.contains('@') {
                    args.extend(["-d", "1"]);
                }
                args.extend(["--", anchor]);
                return args;
            }
            Self::Bookmarks(name) => {
                return vec![
                    "list",
                    "-jp",
                    "-t",
                    "bookmark",
                    "-o",
                    "name,createtxg",
                    "-d",
                    "1",
                    "--",
                    name,
                ];
            }
            Self::Diff { from, to } => {
                let mut args = vec!["diff", "-H", "--", from];
                args.extend(to.as_deref());
                return args;
            }
            Self::DestroyPreview { target, recursive } => {
                let mut args = vec!["destroy", "-nvp"];
                if *recursive {
                    args.push("-r");
                }
                args.extend(["--", target]);
                return args;
            }
            Self::TaskStatus => &["status", "-jpt"],
            Self::TaskUnits => &[
                "list-units",
                "--no-pager",
                "--output=json",
                "zfs-scrub@*.service",
                "zfs-trim@*.service",
            ],
            Self::ZedHistory => &[
                "--system",
                "--no-pager",
                "-o",
                "json",
                "-n",
                "200",
                JOURNAL_FIELDS,
                "-t",
                "zed",
            ],
            Self::UnitHistory => &[
                "--system",
                "--no-pager",
                "-o",
                "json",
                "-n",
                "200",
                JOURNAL_FIELDS,
                "-u",
                "zfs-scrub@*.service",
                "-u",
                "zfs-trim@*.service",
            ],
        };
        fixed.to_vec()
    }
}

/// Outcome of one command, owned so it can outlive the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    Success { stdout: Vec<u8>, stderr: Vec<u8> },
    Error(ReadError),
}

impl Run {
    pub fn capture(&self) -> Capture<'_> {
        match self {
            Self::Success { stdout, stderr } => Capture::Success { stdout, stderr },
            Self::Error(error) => Capture::Error(*error),
        }
    }
}

/// Executes a [`Query`]. The live implementation is [`OpenZfs`]; tests record calls.
pub trait Runner: Send + Sync + 'static {
    fn run(&self, query: Query) -> impl Future<Output = Run> + Send;
}

impl<T: Runner> Runner for std::sync::Arc<T> {
    fn run(&self, query: Query) -> impl Future<Output = Run> + Send {
        (**self).run(query)
    }
}

/// Runs the verified CLI queries as the current, unprivileged user (ADR 0004).
pub struct OpenZfs;

impl Runner for OpenZfs {
    async fn run(&self, query: Query) -> Run {
        run(
            Path::new(query.program()),
            &query.args(),
            MAX_OUTPUT,
            TIMEOUT,
        )
        .await
    }
}

/// Read the same journal sources for the browser and the terminal.
pub(crate) async fn read_history(
    runner: &impl Runner,
) -> Result<Vec<crate::task::Entry>, ReadError> {
    let zed = runner.run(Query::ZedHistory).await;
    let units = runner.run(Query::UnitHistory).await;
    crate::task::history(zed.capture(), units.capture())
}

/// Read the pool summary. Status is only needed to confirm a blank listing.
pub async fn observe_pools(runner: &impl Runner) -> Result<Vec<PoolSummary>, ReadError> {
    let list = runner.run(Query::PoolList).await;
    let status = match &list {
        Run::Success { stdout, .. } if stdout.is_empty() => {
            Some(runner.run(Query::PoolStatus).await)
        }
        _ => None,
    };
    parse_pools(list.capture(), status.as_ref().map(Run::capture))
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("LC_ALL", "C")
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .kill_on_drop(true);
    command
}

/// Key operations can return only success or failure, never native diagnostics.
/// Like [`write`], the command runs to completion (ADR 0030).
pub(crate) async fn quiet_zfs(args: &[String], passphrase: Option<&[u8]>) -> bool {
    let work = async {
        let mut child = command(Path::new(ZFS))
            .kill_on_drop(false)
            .args(args)
            .stdin(if passphrase.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let sent = match passphrase {
            Some(secret) => match child.stdin.take() {
                Some(mut stdin) => {
                    stdin.write_all(secret).await.is_ok() && stdin.write_all(b"\n").await.is_ok()
                }
                None => false,
            },
            None => true,
        };
        Ok::<_, std::io::Error>(child.wait().await?.success() && sent)
    };
    matches!(work.await, Ok(true))
}

/// Run a native write to completion: no timeout, no kill when the caller goes
/// away, and output beyond `limit` drained instead of closing the pipe (ADR 0030).
pub async fn write(program: &Path, args: &[&str], limit: usize) -> Run {
    let spawned = command(program)
        .kill_on_drop(false)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => return Run::Error(spawn_error(&error)),
    };
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (stdout, stderr) = tokio::join!(drain(stdout, limit), drain(stderr, limit));
    match child.wait().await {
        Ok(status) if status.success() => Run::Success { stdout, stderr },
        Ok(status) if status.code().is_some() => Run::Error(failure(args, &stderr)),
        _ => Run::Error(ReadError::CommandFailed),
    }
}

/// Keep the first `limit` bytes and discard the rest, so a chatty child never blocks or gets `EPIPE`.
async fn drain(pipe: Option<impl AsyncRead + Unpin>, limit: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let Some(mut pipe) = pipe else {
        return kept;
    };
    let mut chunk = [0_u8; 8192];
    while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
        let room = limit.saturating_sub(kept.len());
        kept.extend_from_slice(&chunk[..n.min(room)]);
    }
    kept
}

fn spawn_error(error: &std::io::Error) -> ReadError {
    match error.kind() {
        std::io::ErrorKind::NotFound => ReadError::Unavailable,
        std::io::ErrorKind::PermissionDenied => ReadError::Denied,
        _ => ReadError::CommandFailed,
    }
}

/// Run a fixed program without a shell, inherited environment or stdin.
pub async fn run(program: &Path, args: &[&str], limit: usize, timeout: Duration) -> Run {
    let spawned = command(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => return Run::Error(spawn_error(&error)),
    };
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let work = async {
        // Read both pipes together; a full stderr pipe must not stall stdout.
        let (out, err) = tokio::join!(read(stdout, limit), read(stderr, limit));
        (out, err, child.wait().await)
    };
    // On timeout the child is dropped and killed.
    let Ok((out, err, status)) = tokio::time::timeout(timeout, work).await else {
        return Run::Error(ReadError::TimedOut);
    };
    match (out, err, status) {
        (Read::TooLong, _, _) | (_, Read::TooLong, _) => Run::Error(ReadError::Truncated),
        (_, Read::Done(stderr), Ok(_))
            if args.contains(&JOURNAL_FIELDS)
                && stderr.split(|b| *b == b'\n').any(|line| {
                    line.starts_with(b"Hint: You are currently not seeing messages")
                        || line.starts_with(
                            b"No journal files were opened due to insufficient permissions",
                        )
                }) =>
        {
            Run::Error(ReadError::Denied)
        }
        (Read::Done(stdout), Read::Done(stderr), Ok(status)) if status.success() => {
            Run::Success { stdout, stderr }
        }
        (Read::Done(_), Read::Done(stderr), Ok(status)) if status.code().is_some() => {
            Run::Error(failure(args, &stderr))
        }
        _ => Run::Error(ReadError::CommandFailed),
    }
}

// Only recognize explicit C-locale diagnostics. Never propagate the raw text.
fn failure(args: &[&str], stderr: &[u8]) -> ReadError {
    match stderr.split(|&byte| byte == b'\n').next() {
        Some(b"Permission denied the ZFS utilities must be run as root.")
        | Some(b"No journal files were opened due to insufficient permissions.") => {
            ReadError::Denied
        }
        Some(b"invalid option -- 'j'")
            if args.iter().any(|arg| matches!(*arg, "-j" | "-jp" | "-jpt")) =>
        {
            ReadError::UnsupportedOption
        }
        _ => ReadError::CommandFailed,
    }
}

enum Read {
    Done(Vec<u8>),
    TooLong,
    Error,
}

/// Dropping the pipe early makes a chatty child fail with EPIPE instead of blocking.
async fn read(pipe: Option<impl AsyncRead + Unpin>, limit: usize) -> Read {
    let Some(pipe) = pipe else {
        return Read::Error;
    };
    let mut buf = Vec::new();
    match pipe.take(limit as u64 + 1).read_to_end(&mut buf).await {
        Ok(_) if buf.len() > limit => Read::TooLong,
        Ok(_) => Read::Done(buf),
        Err(_) => Read::Error,
    }
}
