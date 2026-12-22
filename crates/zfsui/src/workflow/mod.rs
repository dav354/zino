//! Review and apply changes, independent of HTML.
//!
//! `serve` plans from fresh unprivileged readings, stores one plan per review
//! and rechecks it before the helper checks everything again as root. The web
//! handlers only turn these typed results into pages. This module knows no
//! kind of resource; each kind implements [`Change`] in its own module.

pub(crate) mod datasets;
pub(crate) mod maintenance;
pub(crate) mod plans;

use std::future::Future;
use std::path::Path;
use std::time::Duration;

use crate::change::Passphrase;
use crate::helper::{self, Operation, Reason, Unreachable};
use crate::host::Runner;
use crate::preview::Refusal;

/// How long a preview may be applied.
pub const PLAN_LIFETIME: Duration = Duration::from_secs(120);

/// Why the helper cannot take changes for a dataset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Access {
    /// `serve` itself runs with `--read-only`.
    ServeReadOnly,
    NotRunning,
    NoAnswer,
    /// The running helper predates this kind of change.
    Outdated,
    HelperReadOnly,
    Refused(Reason),
    /// The helper serves scrub and TRIM only.
    MaintenanceOnly,
    /// The helper grants only these other subtrees.
    Outside(Vec<String>),
    /// The helper answered without its scope.
    NoScope,
}

/// What a passphrase in the Apply form got wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PassphraseProblem {
    /// The plan takes no passphrase.
    Unexpected,
    /// The plan takes one passphrase, not a repeated one.
    Repeated,
    Mismatch,
    Invalid,
}

/// Why a review or an Apply produced no change, or what went wrong while it ran.
pub(crate) enum Problem {
    Access(Access),
    /// Planning refused; the refusal explains itself.
    Planning(Refusal),
    /// The change also touches something outside the named grant.
    OutsideGrant(String),
    /// The plan does not fit one helper request.
    TooLarge,
    /// The plan and its passphrase no longer fit one helper request at Apply.
    RequestTooLarge,
    /// No plan ID could be generated.
    NoPlan,
    Expired,
    /// Already applied, another session's or unknown.
    Missing,
    /// The typed name differed from the target; a fresh review follows.
    Unconfirmed,
    Passphrase(PassphraseProblem),
    /// `serve`'s own fresh plan differs; `Some` if planning itself refused.
    Changed(Option<Refusal>),
    /// The helper refused or reported a failure.
    Helper(Reason),
    NotRunning,
    /// The helper did not answer in time; the change may have run.
    UnknownOutcome,
}

impl Problem {
    /// The observed state that explains a refusal, if it carries one.
    pub(crate) fn state(&self) -> &[String] {
        match self {
            Self::Planning(refusal) | Self::Changed(Some(refusal)) => &refusal.state,
            _ => &[],
        }
    }
}

/// What the helper reads back for a change.
pub(crate) type Evidence<C> = <<C as Change>::Request as Operation>::Evidence;

/// A reviewed change that the helper can run.
pub(crate) trait Change: Sync {
    type Request: Operation + Send + Sync;

    /// Plan again from fresh readings; an error means the review no longer holds.
    fn recheck(
        &self,
        runner: &impl Runner,
        socket: &Path,
    ) -> impl Future<Output = Result<(), (Problem, Option<Evidence<Self>>)>> + Send;

    fn request(&self, passphrase: Option<Passphrase>) -> Self::Request;
}

/// What Apply did, with the reading taken afterwards even if it failed.
pub(crate) struct Applied<E> {
    pub(crate) result: Result<(), Problem>,
    pub(crate) evidence: Option<E>,
}

/// Recheck a reviewed change, send it to the helper once and report what it said.
pub(crate) async fn apply<C: Change>(
    change: &C,
    runner: &impl Runner,
    socket: &Path,
    passphrase: Option<Passphrase>,
) -> Applied<Evidence<C>> {
    let failed = |problem, evidence| Applied {
        result: Err(problem),
        evidence,
    };
    if let Err((problem, evidence)) = change.recheck(runner, socket).await {
        return failed(problem, evidence);
    }
    let request = change.request(passphrase);
    if !helper::fits(&request) {
        return failed(Problem::RequestTooLarge, None);
    }
    match helper::call(socket, &request).await {
        Ok(reply) => Applied {
            result: reply.result.map_err(Problem::Helper),
            evidence: Some(reply.evidence),
        },
        Err(Unreachable::NotRunning) => failed(Problem::NotRunning, None),
        // The command may have run; never claim either way.
        Err(Unreachable::NoAnswer) => failed(Problem::UnknownOutcome, None),
    }
}
