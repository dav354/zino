//! Run the fixed, read-only OpenZFS queries with bounded time and output.
//!
//! Callers choose a [`Query`], never an argument vector. Targeted queries use
//! inventory names after `--`. Failures stay distinct from empty results (ADR 0012).

use std::future::Future;
use std::os::fd::{AsRawFd, BorrowedFd};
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
pub(crate) const SMARTCTL: &str = "/usr/sbin/smartctl";
pub(crate) const RSYNC: &str = "/usr/bin/rsync";
const SYSTEMCTL: &str = "/usr/bin/systemctl";
const JOURNALCTL: &str = "/usr/bin/journalctl";
const JOURNAL_FIELDS: &str = "--output-fields=MESSAGE,UNIT,MESSAGE_ID,_UID,_PID";
const DATASET_COLUMNS: &str = "name,guid,type,used,available,referenced,mounted,mountpoint,volsize";
const DATASET_PROPERTIES: &str = "guid,compression,quota,encryption,keystatus";
const DEPENDENCIES: &str = "guid,origin,clones,userrefs,usedbysnapshots,usedbydataset,usedbychildren,usedbyrefreservation,encryptionroot";
const SETTABLE: &str = "guid,compression,atime,recordsize,sync,quota,reservation";
const DEFAULT_QUOTAS: &str = "guid,defaultuserquota,defaultgroupquota";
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
    /// The settable properties of every dataset.
    Settable,
    /// Those of one dataset, which stays fast on a host with thousands of them.
    SettableOf(String),
    /// Of one dataset. Fails before OpenZFS 2.4.
    DefaultQuotas(String),
    /// Every property of one dataset.
    AllProperties(String),
    /// Whether `rsync` is installed.
    Rsync,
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
            | Self::SettableOf(_)
            | Self::DefaultQuotas(_)
            | Self::AllProperties(_)
            | Self::Dependencies(_)
            | Self::Snapshots(_)
            | Self::SnapshotTree(_)
            | Self::SnapshotState { .. }
            | Self::Bookmarks(_)
            | Self::Diff { .. }
            | Self::DestroyPreview { .. } => ZFS,
            Self::Rsync => RSYNC,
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
            Self::SettableOf(name) => return vec!["get", "-jp", SETTABLE, "--", name],
            Self::DefaultQuotas(name) => return vec!["get", "-jp", DEFAULT_QUOTAS, "--", name],
            Self::AllProperties(name) => return vec!["get", "-jp", "all", "--", name],
            Self::Rsync => &["--version"],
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

/// A command that nothing stops by accident: dropping the caller does not kill it, its own
/// process group keeps Ctrl-C in the helper's terminal away from it, and without output
/// pipes losing the helper cannot end it either. It inherits `lock` until it exits.
fn lasting(program: &Path, lock: BorrowedFd<'_>) -> Command {
    let mut command = command(program);
    command
        .kill_on_drop(false)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let lock = lock.as_raw_fd();
    // SAFETY: fcntl is async-signal-safe, and the forked child still has `lock`
    // open. Clearing close-on-exec there keeps other children from inheriting it.
    unsafe {
        command.pre_exec(move || match libc::fcntl(lock, libc::F_SETFD, 0) {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    command
}

/// How a long command on files ended.
pub(crate) struct Ended {
    /// `None` after a signal.
    pub(crate) code: Option<i32>,
    /// Whether it printed anything, if that was asked for.
    pub(crate) output: bool,
}

/// Run a command on the files below `dir`, its working directory, for as long as it takes.
/// `stop` ends it early. Only a comparison has its output read, so losing the
/// helper can end nothing that matters.
pub(crate) async fn on_files(
    program: &Path,
    args: &[&str],
    dir: &std::fs::File,
    lock: BorrowedFd<'_>,
    listen: bool,
    stop: impl Future<Output = ()>,
) -> std::io::Result<Ended> {
    let mut command = lasting(program, lock);
    command
        .args(args)
        .current_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    if listen {
        command.stdout(Stdio::piped());
    }
    let mut child = command.spawn()?;
    let stdout = child.stdout.take();
    let ended = async {
        let output = match stdout {
            // The rest does not matter; closing the pipe ends the command.
            Some(mut stdout) => stdout.read(&mut [0]).await? > 0,
            None => false,
        };
        let code = child.wait().await?.code();
        Ok(Ended { code, output })
    };
    tokio::select! {
        ended = ended => return ended,
        () = stop => {}
    }
    // SIGTERM lets rsync end its own processes too, unlike the SIGKILL of `Child::kill`.
    if let Some(pid) = child.id() {
        // SAFETY: nothing has waited for the child yet, so the ID is still its own.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }
    let code = child.wait().await?.code();
    Ok(Ended {
        code,
        output: false,
    })
}

/// Run a native write to completion and report only whether it succeeded.
///
/// There is no timeout, and `lock` is the write lock (ADR 0030, ADR 0035).
pub async fn write(
    program: &Path,
    args: &[String],
    secret: Option<&[u8]>,
    lock: BorrowedFd<'_>,
) -> bool {
    let mut command = lasting(program, lock);
    command.args(args);
    if secret.is_some() {
        command.stdin(Stdio::piped());
    }
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let sent = match (secret, child.stdin.take()) {
        (None, _) => true,
        (Some(secret), Some(mut stdin)) => {
            stdin.write_all(secret).await.is_ok() && stdin.write_all(b"\n").await.is_ok()
        }
        (Some(_), None) => false,
    };
    child.wait().await.is_ok_and(|status| status.success()) && sent
}

fn spawn_error(error: &std::io::Error) -> ReadError {
    match error.kind() {
        std::io::ErrorKind::NotFound => ReadError::Unavailable,
        std::io::ErrorKind::PermissionDenied => ReadError::Denied,
        _ => ReadError::CommandFailed,
    }
}

/// `smartctl` for one disk. Its exit status describes the disk, so every status is an answer.
pub(crate) async fn smart(node: &str) -> Run {
    let args = crate::smart::args(node);
    run_if(Path::new(SMARTCTL), &args, MAX_OUTPUT, TIMEOUT, |_| true).await
}

/// Run a fixed program without a shell, inherited environment or stdin.
pub async fn run(program: &Path, args: &[&str], limit: usize, timeout: Duration) -> Run {
    run_if(program, args, limit, timeout, |code| code == 0).await
}

async fn run_if(
    program: &Path,
    args: &[&str],
    limit: usize,
    timeout: Duration,
    accept: fn(i32) -> bool,
) -> Run {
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
        (Read::Done(stdout), Read::Done(stderr), Ok(status))
            if status.code().is_some_and(accept) =>
        {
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
        Some(line) if line.starts_with(b"bad property list: invalid property") => {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;

    #[tokio::test]
    async fn a_stop_lets_the_command_end_itself() {
        let dir = std::fs::File::open("/").unwrap();
        let script = "trap 'exit 7' TERM; while :; do :; done";
        let args = ["-c", script];
        let stop = tokio::time::sleep(Duration::from_millis(200));
        let shell = Path::new("/bin/sh");
        let ended = on_files(shell, &args, &dir, dir.as_fd(), true, stop).await;
        assert_eq!(ended.unwrap().code, Some(7));
    }
}
