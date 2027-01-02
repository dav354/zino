//! Scrub and TRIM, version 1 of the protocol (ADR 0022).

use super::{Payload, Reason, Request, Response, Root, Writing};
use zino_core::maintenance::{Op, observe, valid_pool_name};

pub(super) async fn maintain(
    root: &impl Root,
    read_only: bool,
    writing: Option<&Writing>,
    request: Request,
) -> Response {
    if request.op == "hello" {
        if request.pool.is_some() || request.guid.is_some() || request.expect.is_some() {
            return Response::refused(Reason::BadRequest);
        }
        return Response::done(Payload::None);
    }
    let Some(op) = Op::parse(&request.op) else {
        return Response::refused(Reason::UnknownOperation);
    };
    let (false, Some(writing)) = (read_only, writing) else {
        return Response::refused(Reason::ReadOnly);
    };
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
    let wrote = root.zpool(op.args(&pool), writing).await;
    let after = observe(root.status().await.capture(), &pool)
        .ok()
        .flatten()
        .map_or(Payload::None, Payload::Observed);
    let reason = match (&wrote, &after) {
        (Err(_), _) => Some(Reason::CommandFailed),
        (Ok(()), Payload::None) => Some(Reason::Unverified),
        (Ok(()), _) => None,
    };
    Response::answer(reason, after).telling(wrote.err().flatten())
}
