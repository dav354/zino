//! Dataset changes through reviewed plans (ADR 0023).
//!
//! A preview comes from a fresh unprivileged reading and is bound to the
//! helper's grant. Apply plans again and sends the plan only if nothing
//! changed; the helper then checks everything again as root.

use std::path::Path;

use super::plans::Plans;
use super::shares::{self, Accounts};
use super::{Access, Change, PassphraseProblem, Problem};
use crate::messages::{self, Kind};
use crate::preview::{self, Refusal, Refused, Work, create::create};
use zino_core::change::{FileAction, Passphrase, PropertyAction, Setting, in_subtree};
use zino_core::dataset::RestoreInput;
use zino_core::query::Runner;
use zino_core::reason::Reason;
use zino_helper::{self as helper, DatasetOp, DatasetRequest, Grant, Payload, Unreachable};

/// A reviewed change waiting for Apply, with the grant it was planned under.
pub(crate) struct Pending {
    pub(crate) grant: Grant,
    pub(crate) work: Work,
}

/// The helper's grant for `dataset`. `socket` is `None` when `serve` is read-only.
pub(crate) async fn access(socket: Option<&Path>, dataset: &str) -> Result<Grant, Access> {
    let socket = socket.ok_or(Access::ServeReadOnly)?;
    let reply = helper::call(socket, &DatasetRequest::scope())
        .await
        .map_err(|unreachable| match unreachable {
            Unreachable::NotRunning => Access::NotRunning,
            Unreachable::NoAnswer => Access::NoAnswer,
        })?;
    if reply.result == Err(Reason::UnsupportedVersion) {
        return Err(Access::Outdated);
    }
    if reply.read_only {
        return Err(Access::HelperReadOnly);
    }
    match (reply.result, reply.evidence) {
        (Err(reason), _) => Err(Access::Refused(reason)),
        (Ok(()), Payload::Scope(grants)) if grants.is_empty() => Err(Access::MaintenanceOnly),
        (Ok(()), Payload::Scope(grants)) => helper::covering(&grants, dataset)
            .cloned()
            .ok_or_else(|| Access::Outside(grants.into_iter().map(|grant| grant.name).collect())),
        _ => Err(Access::NoScope),
    }
}

/// Ask the helper to inspect a restore's source and target; `serve` cannot see the snapshot.
pub(crate) async fn inspect_restore(
    socket: &Path,
    grant: &Grant,
    input: RestoreInput,
) -> Result<Work, Refusal> {
    let fail = |kind, problem: &str| Refusal {
        heading: "Review file restore".into(),
        ..preview::refuse(
            kind,
            format!(
                "{} Nothing was planned.",
                problem.trim_end_matches(" Nothing ran.")
            ),
        )
    };
    let request = DatasetRequest::new(grant.clone(), DatasetOp::RestorePreview(input));
    if !helper::fits(&request) {
        return Err(fail(
            Refused::Invalid,
            "The file names do not fit in one helper request.",
        ));
    }
    let answer = helper::call(socket, &request).await.map_err(|_| {
        fail(
            Refused::ReadFailed,
            "The helper did not answer the restore preview.",
        )
    })?;
    match (answer.result, answer.evidence) {
        (Ok(()), Payload::RestoreReview(review)) => Ok(Work::Restore(review)),
        (Err(reason), _) => Err(Refusal {
            reason: Some(reason),
            ..fail(Refused::Conflict, messages::reason(reason, Kind::Restore))
        }),
        _ => Err(fail(
            Refused::ReadFailed,
            "The helper did not return a restore preview.",
        )),
    }
}

/// Plan property changes, and rewriting the existing files afterwards if `rewrite` is set.
pub(crate) async fn property(
    runner: &impl Runner,
    dataset: &str,
    wanted: Vec<(Setting, PropertyAction)>,
    rewrite: bool,
    grant: &str,
) -> Result<Work, Refusal> {
    let plans = preview::properties(runner, dataset, wanted).await?;
    let rewrite = match rewrite {
        true => Some(preview::files::preview(runner, dataset, &FileAction::Rewrite, grant).await?),
        false => None,
    };
    Ok(Work::Property(plans, rewrite))
}

/// Plan to give all files the access of their top directory, with a snapshot of this name first.
pub(crate) async fn permissions(
    runner: &impl Runner,
    dataset: &str,
    snapshot: Option<&str>,
    grant: &str,
) -> Result<Work, Refusal> {
    let (_, _, top) = shares::top(runner, dataset).await?;
    let access = Accounts::read(runner).await.describe(&top);
    let action = FileAction::Permissions(Box::new(top));
    let mut review = preview::files::preview(runner, dataset, &action, grant).await?;
    review.access = access;
    if let Some(name) = snapshot {
        review.snapshot = Some(preview::snapshot(runner, dataset, false, name).await?);
    }
    Ok(Work::Files(review))
}

/// Plan the same operation again from fresh readings.
pub(crate) async fn replan(
    runner: &impl Runner,
    socket: &Path,
    work: &Work,
    grant: &Grant,
) -> Result<Work, Refusal> {
    let dataset = work.dataset();
    match work {
        Work::Restore(review) => inspect_restore(socket, grant, review.plan.input.clone()).await,
        Work::Destructive(plan) => {
            preview::destructive::preview(runner, &plan.action, &grant.name).await
        }
        Work::Create { plan, preset } => {
            create(
                runner,
                dataset,
                plan.name.clone(),
                *preset,
                plan.volume,
                plan.properties.clone(),
                plan.encrypted,
            )
            .await
        }
        Work::Key(plan) => preview::keys::preview(runner, dataset, plan.action, &grant.name).await,
        Work::Clone(plan) => {
            preview::clone::clone_snapshot(runner, &plan.snapshot.name, &plan.name).await
        }
        Work::Snapshot(plan) => preview::snapshot(runner, dataset, plan.recursive, &plan.name)
            .await
            .map(Work::Snapshot),
        Work::Files(review) => {
            let action = &review.work.action;
            if let FileAction::Permissions(_) = action {
                let snapshot = review.snapshot.as_ref().map(|plan| plan.name.as_str());
                return permissions(runner, dataset, snapshot, &grant.name).await;
            }
            preview::files::preview(runner, dataset, action, &grant.name)
                .await
                .map(Work::Files)
        }
        Work::Property(plans, rewrite) => {
            let wanted = plans.iter().map(|p| (p.setting, p.action.clone()));
            let wanted = wanted.collect();
            property(runner, dataset, wanted, rewrite.is_some(), &grant.name).await
        }
    }
}

/// Store a previewed plan for `session` under `grant` and return its ID.
pub(crate) fn store(
    plans: &Plans<Pending>,
    session: &str,
    work: Work,
    grant: Grant,
) -> Result<String, Problem> {
    if let Work::Clone(plan) = &work
        && !in_subtree(&plan.parent.name, &grant.name)
    {
        return Err(Problem::OutsideGrant(grant.name));
    }
    let fits = |request| helper::fits_apply(request, work.passphrase());
    if !work.requests(&grant, None).iter().all(fits) {
        return Err(Problem::TooLarge);
    }
    let confirm = work.confirm();
    plans
        .insert(session, Pending { grant, work }, confirm)
        .ok_or(Problem::NoPlan)
}

/// The passphrase a plan takes from the Apply form, checked before anything runs.
pub(crate) fn passphrase(
    work: &Work,
    passphrase: Option<Passphrase>,
    repeated: Option<Passphrase>,
) -> Result<Option<Passphrase>, PassphraseProblem> {
    if !work.passphrase() {
        return match (passphrase, repeated) {
            (None, None) => Ok(None),
            _ => Err(PassphraseProblem::Unexpected),
        };
    }
    if work.repeat_passphrase() && passphrase != repeated {
        return Err(PassphraseProblem::Mismatch);
    }
    if !work.repeat_passphrase() && repeated.is_some() {
        return Err(PassphraseProblem::Repeated);
    }
    passphrase
        .filter(Passphrase::valid)
        .map(Some)
        .ok_or(PassphraseProblem::Invalid)
}

impl Change for Pending {
    type Request = DatasetRequest;

    /// The same checks as the preview; any difference means a fresh review.
    async fn recheck(
        &self,
        runner: &impl Runner,
        socket: &Path,
    ) -> Result<(), (Problem, Option<Payload>)> {
        match replan(runner, socket, &self.work, &self.grant).await {
            Ok(observed) if self.work.same_plan(&observed) => Ok(()),
            Ok(_) => Err((Problem::Changed(None), None)),
            Err(refusal) => Err((Problem::Changed(Some(refusal)), None)),
        }
    }

    fn requests(&self, passphrase: Option<Passphrase>) -> Vec<DatasetRequest> {
        self.work.requests(&self.grant, passphrase)
    }
}
