//! Check the wire response against the request before the browser reports success.

use super::{DatasetOp, DatasetRequest, Grant, Reason, Request, Response, RestoreResult};
use crate::change::Row;
use crate::dataset::{Comparison, RestoreReview, compare::MAX_DIFF_REPLY};
use crate::maintenance::Observed;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
pub struct Reply<T> {
    pub read_only: bool,
    pub result: Result<(), Reason>,
    /// A failed command may still have a useful reading.
    pub evidence: T,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DatasetEvidence {
    Scope(Option<Grant>),
    Snapshots(BTreeMap<String, u64>),
    Property(Vec<Row>),
    Created,
    KeyVerified,
    DestructiveVerified,
    Comparison(Comparison),
    RestoreReview(RestoreReview),
    Restored(u64),
    Unavailable,
}

pub trait Operation: Serialize {
    type Evidence;
    fn reply_limit(&self) -> u64 {
        super::socket::MAX_REPLY
    }
    fn client_timeout(&self) -> std::time::Duration {
        super::socket::CLIENT_TIMEOUT
    }
    fn evidence(&self, response: Response) -> Option<Self::Evidence>;
}

impl Response {
    pub(super) fn check<T: Operation>(self, request: &T) -> Option<Reply<T::Evidence>> {
        if self.ok != self.reason.is_none() {
            return None;
        }
        Some(Reply {
            read_only: self.read_only,
            result: self.reason.map_or(Ok(()), Err),
            evidence: request.evidence(self)?,
        })
    }
}

impl Operation for Request {
    type Evidence = Option<Observed>;

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        if response.scope.is_some()
            || response.created.is_some()
            || response.rows.is_some()
            || response.comparison.is_some()
            || response.restore.is_some()
        {
            return None;
        }
        if self.op == "hello" {
            return response.observed.is_none().then_some(None);
        }
        // A task can finish before the helper reads its state back.
        (!response.ok || !response.read_only).then_some(response.observed)
    }
}

impl Operation for DatasetRequest {
    type Evidence = DatasetEvidence;

    fn client_timeout(&self) -> std::time::Duration {
        if matches!(self.op, DatasetOp::Restore { .. }) {
            std::time::Duration::from_secs(120)
        } else {
            super::socket::CLIENT_TIMEOUT
        }
    }

    fn reply_limit(&self) -> u64 {
        if matches!(self.op, DatasetOp::Compare { .. }) {
            MAX_DIFF_REPLY
        } else {
            super::socket::MAX_REPLY
        }
    }

    fn evidence(&self, response: Response) -> Option<Self::Evidence> {
        use DatasetEvidence::*;
        if response.observed.is_some() {
            return None;
        }
        if let Some(restore) = response.restore {
            if !response.ok
                || response.read_only
                || response.scope.is_some()
                || response.created.is_some()
                || response.rows.is_some()
                || response.comparison.is_some()
            {
                return None;
            }
            return match (&self.op, restore) {
                (DatasetOp::RestorePreview { input, .. }, RestoreResult::Review(review))
                    if &review.plan.input == input
                        && review.plan.file.supported()
                        && review.available_bytes >= review.plan.file.bytes =>
                {
                    Some(RestoreReview(review))
                }
                (DatasetOp::Restore { plan, .. }, RestoreResult::Verified(bytes))
                    if plan.file.bytes == bytes =>
                {
                    Some(Restored(bytes))
                }
                _ => None,
            };
        }
        if let Some(comparison) = response.comparison {
            return (matches!(self.op, DatasetOp::Compare { .. })
                && response.ok
                && !response.read_only
                && response.scope.is_none()
                && response.created.is_none()
                && response.rows.is_none()
                && comparison.valid())
            .then_some(Comparison(comparison));
        }
        if matches!(self.op, DatasetOp::Scope) {
            return (response.created.is_none() && response.rows.is_none())
                .then_some(Scope(response.scope));
        }
        if response.scope.is_some() || response.ok && response.read_only {
            return None;
        }
        match (&self.op, response.created, response.rows) {
            (_, None, None) if !response.ok => Some(Unavailable),
            (DatasetOp::Create { .. } | DatasetOp::Clone { .. }, None, None) => Some(Created),
            (DatasetOp::Destructive { .. }, None, None) => Some(DestructiveVerified),
            (DatasetOp::Key { .. }, None, None) => Some(KeyVerified),
            (DatasetOp::Snapshot { plan, .. }, Some(created), None) => {
                let names = plan.names();
                if response.ok && names.len() != created.len() {
                    return None;
                }
                if created
                    .iter()
                    .any(|(name, at)| !names.contains(name) || *at > 253_402_300_799)
                {
                    return None;
                }
                Some(Snapshots(created))
            }
            (DatasetOp::Property { plan, .. }, None, Some(rows))
                if !response.ok || plan.verified(&rows) =>
            {
                Some(Property(rows))
            }
            _ => None,
        }
    }
}
