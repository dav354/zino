//! Scrub and TRIM, version 1 of the protocol (ADR 0022).

use super::{Reason, Request, Response, Root, refuse};
use crate::host::Run;
use crate::maintenance::{Op, observe, valid_pool_name};

pub(super) async fn maintain(root: &impl Root, read_only: bool, line: &[u8]) -> Response {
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
