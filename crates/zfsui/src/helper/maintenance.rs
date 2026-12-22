//! Scrub and TRIM, version 1 of the protocol (ADR 0022).

use super::{Payload, Reason, Request, Response, Root};
use crate::host::Run;
use crate::maintenance::{Op, observe, valid_pool_name};

pub(super) async fn maintain(root: &impl Root, read_only: bool, request: Request) -> Response {
    if request.op == "hello" {
        if request.pool.is_some() || request.guid.is_some() || request.expect.is_some() {
            return Response::refused(Reason::BadRequest);
        }
        return Response::done(Payload::None);
    }
    let Some(op) = Op::parse(&request.op) else {
        return Response::refused(Reason::UnknownOperation);
    };
    if read_only {
        return Response::refused(Reason::ReadOnly);
    }
    let (Some(pool), Some(guid), Some(expect)) = (request.pool, request.guid, request.expect)
    else {
        return Response::refused(Reason::BadRequest);
    };
    if !valid_pool_name(&pool) {
        return Response::refused(Reason::InvalidPool);
    }
    let status = root.status().await;
    let observed = match observe(status.capture(), &pool) {
        Ok(Some(observed)) => observed,
        Ok(None) => return Response::refused(Reason::UnknownPool),
        Err(_) => return Response::refused(Reason::StatusFailed),
    };
    let refuse = |reason, observed| Response::answer(Some(reason), Payload::Observed(observed));
    if observed.guid != guid || expect.guid != guid {
        return refuse(Reason::IdentityChanged, observed);
    }
    if observed != expect {
        return refuse(Reason::Stale, observed);
    }
    if !op.allowed(&observed) {
        return refuse(Reason::NotAllowed, observed);
    }
    let result = root.zpool(op.args(&pool)).await;
    let after = observe(root.status().await.capture(), &pool)
        .ok()
        .flatten()
        .map_or(Payload::None, Payload::Observed);
    let reason = match result {
        Run::Success { .. } => None,
        Run::Error(_) => Some(Reason::CommandFailed),
    };
    Response::answer(reason, after)
}
