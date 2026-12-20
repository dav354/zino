//! The foreground write helper (ADR 0022).
//!
//! Started with `sudo`, it serves one account over `/run/zfsui/<uid>.sock`.
//! Every connection carries one JSON request and gets one JSON response. The
//! helper validates the pool and the expected state against its own root
//! reading and runs a fixed `zpool` argument vector; nothing else.
//!
//! Version 1 carries scrub and TRIM. Version 2 carries dataset operations,
//! available only with an explicit `--datasets` subtree (ADR 0023).

mod datasets;
mod maintenance;
mod protocol;
mod socket;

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
        Ok(VERSION) => maintenance::maintain(root, read_only, line).await,
        Ok(DATASET_VERSION) => datasets::datasets(root, read_only, grant, line).await,
        Ok(_) => refuse(read_only, Reason::UnsupportedVersion, None),
        Err(_) => refuse(read_only, Reason::BadRequest, None),
    }
}
