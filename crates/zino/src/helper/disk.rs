//! The SMART reading of one pool member, version 3 of the protocol (ADR 0041).

use super::{DiskRequest, Payload, Reason, Response, Root};
use crate::maintenance::valid_pool_name;
use crate::query::{Query, Run};
use crate::smart::{self, Smart};
use crate::zpool::ReadError;

/// The request names a member by its GUID; the device comes from the helper's own reading.
pub(super) async fn read(root: &impl Root, request: DiskRequest) -> Response {
    if !valid_pool_name(&request.pool) {
        return Response::refused(Reason::InvalidPool);
    }
    let status = root.read(Query::PoolStatus).await;
    let Ok(topology) = crate::discovery::pool_status(status.capture(), None) else {
        return Response::refused(Reason::StatusFailed);
    };
    let Some(pool) = topology.pools.get(&request.pool) else {
        return Response::refused(Reason::UnknownPool);
    };
    let member = pool.member(&request.guid);
    let Some(path) = member.and_then(|disk| disk.open_path()) else {
        return Response::refused(Reason::IdentityChanged);
    };
    let smart = match root.smart(path.to_owned()).await {
        Run::Success { stdout, .. } => smart::parse(&stdout),
        Run::Error(ReadError::Unavailable) => Some(Smart::Missing),
        Run::Error(ReadError::TimedOut) => return Response::refused(Reason::TimedOut),
        Run::Error(_) => None,
    };
    match smart {
        Some(smart) => Response::done(Payload::Smart(smart)),
        None => Response::refused(Reason::CommandFailed),
    }
}
