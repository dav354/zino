//! Review and apply changes, independent of HTML.
//!
//! `serve` plans from fresh unprivileged readings, stores one plan per review
//! and rechecks it before the helper checks everything again as root. The web
//! handlers only turn these typed results into pages. This module knows no
//! kind of resource; each kind implements [`Change`] in its own module.

pub(crate) mod accounts;
pub(crate) mod datasets;
pub(crate) mod disk;
pub(crate) mod maintenance;
pub(crate) mod nfsd;
pub(crate) mod parameters;
pub(crate) mod plans;
pub(crate) mod schedules;
pub(crate) mod selftests;
pub(crate) mod settings;
pub(crate) mod shares;
pub(crate) mod sharing;
pub(crate) mod snapshots;
pub(crate) mod temperature;
pub(crate) mod upgrade;

use std::future::Future;
use std::path::Path;
use std::time::Duration;

use crate::preview::Refusal;
use zino_core::change::Passphrase;
use zino_core::native::NativeText;
use zino_core::query::Runner;
use zino_core::reason::Reason;
use zino_helper::{self as helper, Grant, Operation, Scope, Unreachable, Write};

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

impl From<Unreachable> for Access {
    fn from(unreachable: Unreachable) -> Self {
        match unreachable {
            Unreachable::NotRunning => Self::NotRunning,
            Unreachable::NoAnswer => Self::NoAnswer,
        }
    }
}

/// Ask a helper that could change something. `socket` is `None` when `serve` is read-only.
async fn ask<T: Operation>(socket: Option<&Path>, request: &T) -> Result<T::Evidence, Access> {
    let reply = helper::call(socket.ok_or(Access::ServeReadOnly)?, request).await?;
    if reply.result == Err(Reason::UnsupportedVersion) {
        return Err(Access::Outdated);
    }
    if reply.read_only {
        return Err(Access::HelperReadOnly);
    }
    reply.result.map_err(Access::Refused)?;
    Ok(reply.evidence)
}

/// The grant for `dataset`, if the helper can use it now.
pub(crate) fn covering(scope: &Scope, dataset: &str) -> Result<Grant, Access> {
    match scope.covering(dataset) {
        Some(grant) => grant.cloned().map_err(Access::Refused),
        None => Err(Access::Outside(scope.names().map(Into::into).collect())),
    }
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
    /// The job to stop is not running any more.
    JobEnded,
    Passphrase(PassphraseProblem),
    /// `serve`'s own fresh plan differs; `Some` if planning itself refused.
    Changed(Option<Refusal>),
    /// The helper refused or reported a failure, with what the native command said.
    Helper(Reason, Option<NativeText>),
    NotRunning,
    /// The helper did not answer in time; the change may have run.
    UnknownOutcome,
    /// One of several commands failed; those before it succeeded.
    Partial {
        done: Vec<&'static str>,
        failed: &'static str,
        skipped: Vec<&'static str>,
        cause: Box<Problem>,
    },
}

impl Problem {
    /// This problem of the step after the first `done` ones.
    pub(crate) fn after(self, steps: &[&'static str], done: usize) -> Self {
        Self::Partial {
            done: steps[..done].to_vec(),
            failed: steps[done],
            skipped: steps[done + 1..].to_vec(),
            cause: Box::new(self),
        }
    }

    /// What the native command said that failed.
    pub(crate) fn native(&self) -> Option<&NativeText> {
        match self {
            Self::Helper(_, native) => native.as_ref(),
            Self::Partial { cause, .. } => cause.native(),
            _ => None,
        }
    }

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
    type Request: Write + Send + Sync;

    /// Plan again from fresh readings; an error means the review no longer holds.
    fn recheck(
        &self,
        runner: &impl Runner,
        socket: &Path,
    ) -> impl Future<Output = Result<(), (Problem, Option<Evidence<Self>>)>> + Send;

    /// The native commands to run, in order.
    fn requests(&self, passphrase: Option<Passphrase>) -> Vec<Self::Request>;
}

/// What Apply did, with the reading taken afterwards even if it failed.
pub(crate) struct Applied<E> {
    pub(crate) result: Result<(), Problem>,
    /// Whether the helper was asked to run anything.
    pub(crate) sent: bool,
    /// How many requests succeeded before the result.
    pub(crate) completed: usize,
    /// One reading per answered request, or the one that stopped the recheck.
    pub(crate) evidence: Vec<E>,
}

/// Recheck a reviewed change and send each request to the helper once. The first failure
/// ends it, so that later commands never build on an unknown state. The helper logs `person`.
pub(crate) async fn apply<C: Change>(
    change: &C,
    runner: &impl Runner,
    socket: &Path,
    person: &str,
    passphrase: Option<Passphrase>,
) -> Applied<Evidence<C>> {
    let mut applied = Applied {
        result: Ok(()),
        sent: false,
        completed: 0,
        evidence: Vec::new(),
    };
    if let Err((problem, evidence)) = change.recheck(runner, socket).await {
        applied.result = Err(problem);
        applied.evidence.extend(evidence);
        return applied;
    }
    let requests = change.requests(passphrase).into_iter();
    let requests: Vec<_> = requests.map(|request| request.by(person)).collect();
    if !requests.iter().all(helper::fits) {
        applied.result = Err(Problem::RequestTooLarge);
        return applied;
    }
    for request in &requests {
        applied.sent = true;
        applied.result = match helper::call(socket, request).await {
            Ok(reply) => {
                applied.evidence.push(reply.evidence);
                let native = reply.native;
                reply
                    .result
                    .map_err(|reason| Problem::Helper(reason, native))
            }
            Err(Unreachable::NotRunning) => Err(Problem::NotRunning),
            // The command may have run; never claim either way.
            Err(Unreachable::NoAnswer) => Err(Problem::UnknownOutcome),
        };
        if applied.result.is_err() {
            break;
        }
        applied.completed += 1;
    }
    applied
}
