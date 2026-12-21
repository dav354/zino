//! The foreground write helper (ADR 0022).
//!
//! Started with `sudo`, it serves one account over `/run/zfsui/<uid>.sock`.
//! Every connection carries one JSON request and gets one JSON response. The
//! helper validates the pool and the expected state against its own root
//! reading and runs a fixed `zpool` or `zfs` argument vector.
//!
//! Version 1 carries scrub and TRIM. Version 2 carries dataset operations,
//! available only with an explicit `--datasets` subtree (ADR 0023).

mod compare;
mod datasets;
mod maintenance;
mod protocol;
mod reply;
mod socket;

pub use reply::{DatasetEvidence, Operation, Reply};

pub use datasets::{GrantError, resolve};
pub use protocol::{
    DATASET_VERSION, DatasetOp, DatasetRequest, Grant, Reason, Request, Response, VERSION, fits,
};
pub use socket::{
    Listen, SOCKET_DIR, StartError, Unreachable, answer, bind, call, serve, socket_path,
};

use std::future::Future;
use std::path::Path;

use serde::Deserialize;

use crate::host::{self, OpenZfs, Query, Run, Runner};
use crate::maintenance::Observed;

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
        comparison: None,
    }
}

/// Only the version decides which request type to accept.
#[derive(Deserialize)]
struct Envelope {
    version: u32,
}

/// Decode the payload once, after selecting its protocol by version.
enum Incoming {
    Maintenance(Request),
    Dataset(DatasetRequest),
}

impl Incoming {
    fn decode(line: &[u8]) -> Result<Self, Reason> {
        let Envelope { version } = serde_json::from_slice(line).map_err(|_| Reason::BadRequest)?;
        match version {
            VERSION => serde_json::from_slice(line).map(Self::Maintenance),
            DATASET_VERSION => serde_json::from_slice(line).map(Self::Dataset),
            _ => return Err(Reason::UnsupportedVersion),
        }
        .map_err(|_| Reason::BadRequest)
    }

    fn reply_limit(&self) -> u64 {
        match self {
            Self::Maintenance(request) => request.reply_limit(),
            Self::Dataset(request) => request.reply_limit(),
        }
    }

    async fn run(self, root: &impl Root, read_only: bool, grant: Option<&Grant>) -> Response {
        match self {
            Self::Maintenance(request) => maintenance::maintain(root, read_only, request).await,
            Self::Dataset(request) if matches!(request.op, DatasetOp::Compare { .. }) => {
                // Leave time to send the larger reply within the existing client deadline.
                tokio::time::timeout(
                    std::time::Duration::from_secs(30),
                    datasets::datasets(root, read_only, grant, request),
                )
                .await
                .unwrap_or_else(|_| refuse(read_only, Reason::StatusFailed, None))
            }
            Self::Dataset(request) => datasets::datasets(root, read_only, grant, request).await,
        }
    }
}

/// Validate one request and run at most one command.
pub async fn handle(
    root: &impl Root,
    read_only: bool,
    grant: Option<&Grant>,
    line: &[u8],
) -> Response {
    match Incoming::decode(line) {
        Ok(request) => request.run(root, read_only, grant).await,
        Err(reason) => refuse(read_only, reason, None),
    }
}
