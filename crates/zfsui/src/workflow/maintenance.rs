//! Scrub and TRIM through reviewed plans and the helper (ADR 0022).

use std::path::Path;

use super::{Access, Change, Problem};
use crate::change::Passphrase;
use crate::helper::{self, Reason, Request, Unreachable};
use crate::host::{Query, Runner};
use crate::maintenance::{self, Observed, Op};
use crate::messages;
use crate::preview::{Refusal, Refused};

/// A reviewed operation waiting for Apply, with the state it was planned from.
pub(crate) struct Plan {
    pub(crate) op: Op,
    pub(crate) pool: String,
    pub(crate) expect: Observed,
}

/// Whether a write-capable helper answers; scrub and TRIM need no named grant.
pub(crate) async fn access(socket: &Path) -> Result<(), Access> {
    match helper::call(socket, &Request::hello()).await {
        Ok(hello) if hello.result.is_ok() && !hello.read_only => Ok(()),
        Ok(_) => Err(Access::HelperReadOnly),
        Err(Unreachable::NotRunning) => Err(Access::NotRunning),
        Err(Unreachable::NoAnswer) => Err(Access::NoAnswer),
    }
}

impl Change for Plan {
    type Request = Request;

    /// The pool still has exactly the planned state.
    async fn recheck(
        &self,
        runner: &impl Runner,
        _socket: &Path,
    ) -> Result<(), (Problem, Option<Option<Observed>>)> {
        let status = runner.run(Query::TaskStatus).await;
        match maintenance::observe(status.capture(), &self.pool) {
            Ok(Some(now)) if now == self.expect => Ok(()),
            Ok(Some(now)) => Err((Problem::Changed(None), Some(Some(now)))),
            Ok(None) => Err((Problem::Helper(Reason::UnknownPool), None)),
            Err(error) => Err((
                Problem::Planning(Refusal {
                    kind: Refused::ReadFailed,
                    heading: self.op.label(&self.expect).into(),
                    problem: format!(
                        "Could not read pool status: {}. Nothing ran.",
                        messages::describe(error)
                    ),
                    state: Vec::new(),
                }),
                None,
            )),
        }
    }

    fn request(&self, _passphrase: Option<Passphrase>) -> Request {
        Request::apply(self.op, &self.pool, self.expect.clone())
    }
}
