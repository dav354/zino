//! Policies for snapshots through a reviewed plan and the helper (ADR 0032).

use std::path::Path;

use super::{Change, Problem};
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::change::Passphrase;
use zino_core::dataset;
use zino_core::query::Runner;
use zino_core::schedule::policy::{self, Policy};
use zino_core::schedule::snapshots::{self, QUERY, Readings, SnapshotPlan, State};
use zino_helper::{Payload, ScheduleOp, ScheduleRequest};

pub(crate) const NAME: &str = "sanoid does not get this name right. It works only with letters, digits, `_`, `-`, `.`, `:` and `/`, and not if the name begins with `template`. A policy of the dataset above, with everything below, includes it.";

pub(crate) fn refusal(refused: snapshots::Refused) -> Refusal {
    let (kind, text) = match refused {
        snapshots::Refused::Unread(error) => {
            return read_failed("the policies for snapshots", error);
        }
        snapshots::Refused::Missing => (
            Refused::Conflict,
            "sanoid is not installed. Install it to take snapshots by a schedule.".to_owned(),
        ),
        snapshots::Refused::Foreign => (
            Refused::Conflict,
            "Zino's file with the policies or one of its units was changed by hand, so Zino leaves it alone. Undo that change first, or move the policy to /etc/sanoid/sanoid.conf.".to_owned(),
        ),
        snapshots::Refused::Policy(policy::Refused::Name) => (Refused::Invalid, NAME.to_owned()),
        snapshots::Refused::Policy(policy::Refused::Overlap(other)) => (
            Refused::Conflict,
            format!(
                "The policy of {other} covers the same snapshots. Change that one, or end it first."
            ),
        ),
        snapshots::Refused::Unchanged => (
            Refused::Conflict,
            "The dataset already has this schedule.".to_owned(),
        ),
    };
    refuse(kind, format!("{text} Nothing was planned."))
}

pub(crate) async fn state(runner: &impl Runner) -> Result<State, Refusal> {
    let (host, units) = futures_util::future::join(runner.snapshots(), runner.run(QUERY)).await;
    let state = Readings { host, units }.state();
    state.map_err(|error| refusal(snapshots::Refused::Unread(error)))
}

/// The plan as it would be now. A policy belongs to the dataset with its GUID, not to the name.
pub(crate) async fn plan(
    runner: &impl Runner,
    dataset: &str,
    after: Option<Policy>,
) -> Result<SnapshotPlan, Refusal> {
    let state = state(runner).await?;
    if let Some(policy) = &after {
        let found = dataset::find(|query| runner.run(query), dataset).await;
        let found = found.map_err(|error| read_failed("this dataset", error))?;
        if found.is_none_or(|found| found.guid != policy.guid) {
            let text = "The dataset is not there any more, or another one has its name. Nothing was planned.";
            return Err(refuse(Refused::NotFound, text.into()));
        }
    }
    SnapshotPlan::inspect(&state, dataset, after).map_err(refusal)
}

impl Change for SnapshotPlan {
    type Request = ScheduleRequest;

    async fn recheck(
        &self,
        runner: &impl Runner,
        _: &Path,
    ) -> Result<(), (Problem, Option<Payload>)> {
        match plan(runner, &self.dataset, self.after.clone()).await {
            Ok(now) if now == *self => Ok(()),
            Ok(_) => Err((Problem::Changed(None), None)),
            Err(refusal) => Err((Problem::Changed(Some(refusal)), None)),
        }
    }

    fn requests(&self, _: Option<Passphrase>) -> Vec<ScheduleRequest> {
        let op = ScheduleOp::Snapshots(Box::new(self.clone()));
        vec![ScheduleRequest::new(op)]
    }
}
