//! SMART values of one disk through the helper (ADR 0041).

use std::path::Path;

use super::Access;
use zino_core::reason::Reason;
use zino_core::smart::Smart;
use zino_helper::{self as helper, DiskRequest, Unreachable};

/// `socket` is `None` when `serve` is read-only.
pub(crate) async fn smart(socket: Option<&Path>, pool: &str, guid: u64) -> Result<Smart, Access> {
    let socket = socket.ok_or(Access::ServeReadOnly)?;
    let request = DiskRequest::new(pool, guid);
    let reply = helper::call(socket, &request)
        .await
        .map_err(|unreachable| match unreachable {
            Unreachable::NotRunning => Access::NotRunning,
            Unreachable::NoAnswer => Access::NoAnswer,
        })?;
    match (reply.result, reply.evidence) {
        (Err(Reason::UnsupportedVersion), _) => Err(Access::Outdated),
        (Err(reason), _) => Err(Access::Refused(reason)),
        (Ok(()), Some(smart)) => Ok(smart),
        (Ok(()), None) => Err(Access::NoAnswer),
    }
}
