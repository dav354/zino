//! Run the fixed, read-only OpenZFS queries with bounded time and output.
//!
//! Callers choose a [`Query`], never an argument vector, so no request can reach
//! the command line. Failures stay distinct from empty results (ADR 0012).

use std::future::Future;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::PoolSummary;
use crate::zpool::{Capture, ReadError, parse_pools};

pub const TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_OUTPUT: usize = 4 << 20;
const ZPOOL: &str = "/usr/sbin/zpool";

/// The complete set of host queries the explorer may run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Query {
    PoolList,
    PoolStatus,
}

impl Query {
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::PoolList => &["list", "-jp", "-o", "name,guid,health,size,allocated,free"],
            Self::PoolStatus => &["status", "-j"],
        }
    }
}

/// Outcome of one command, owned so it can outlive the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    Success { stdout: Vec<u8>, stderr: Vec<u8> },
    Failed,
    TimedOut,
    Truncated,
}

impl Run {
    pub fn capture(&self) -> Capture<'_> {
        match self {
            Self::Success { stdout, stderr } => Capture::Success { stdout, stderr },
            Self::Failed => Capture::Failed,
            Self::TimedOut => Capture::TimedOut,
            Self::Truncated => Capture::Truncated,
        }
    }
}

/// Executes a [`Query`]. The live implementation is [`Zpool`]; tests record calls.
pub trait Runner: Send + Sync + 'static {
    fn run(&self, query: Query) -> impl Future<Output = Run> + Send;
}

impl<T: Runner> Runner for std::sync::Arc<T> {
    fn run(&self, query: Query) -> impl Future<Output = Run> + Send {
        (**self).run(query)
    }
}

/// Runs `/usr/sbin/zpool` as the current, unprivileged user (ADR 0004).
pub struct Zpool;

impl Runner for Zpool {
    async fn run(&self, query: Query) -> Run {
        run(Path::new(ZPOOL), query.args(), MAX_OUTPUT, TIMEOUT).await
    }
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

/// Run a fixed program without a shell, inherited environment or stdin.
pub async fn run(program: &Path, args: &[&str], limit: usize, timeout: Duration) -> Run {
    let spawned = Command::new(program)
        .args(args)
        .env_clear()
        .env("LC_ALL", "C")
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let Ok(mut child) = spawned else {
        return Run::Failed;
    };
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let work = async {
        // Read both pipes together; a full stderr pipe must not stall stdout.
        let (out, err) = tokio::join!(read(stdout, limit), read(stderr, limit));
        (out, err, child.wait().await)
    };
    // On timeout the child is dropped and killed.
    let Ok((out, err, status)) = tokio::time::timeout(timeout, work).await else {
        return Run::TimedOut;
    };
    match (out, err, status) {
        (Read::TooLong, _, _) | (_, Read::TooLong, _) => Run::Truncated,
        (Read::Done(stdout), Read::Done(stderr), Ok(status)) if status.success() => {
            Run::Success { stdout, stderr }
        }
        _ => Run::Failed,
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
