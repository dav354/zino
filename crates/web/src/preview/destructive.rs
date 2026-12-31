//! Unprivileged destroy and rollback reviews.

use super::{Refusal, Refused, Work, in_subtree, read_failed, refuse};
use zino_core::change::{Destructive, DestructiveAction, DestructiveBlocked};
use zino_core::dataset;
use zino_core::format::iec;
use zino_core::query::{Query, Runner};
use zino_core::reason::Reason;
use zino_core::schedule::policy::Policies;
use zino_core::share;

pub(crate) async fn preview(
    runner: &impl Runner,
    action: &DestructiveAction,
    grant: &str,
) -> Result<Work, Refusal> {
    let plan = action
        .inspect(|query| runner.run(query), grant)
        .await
        .map_err(|why| {
            let mut refusal = match why {
                DestructiveBlocked::Invalid => refuse(
                    Refused::Invalid,
                    "Use a valid full dataset or snapshot name. Nothing was planned.".into(),
                ),
                DestructiveBlocked::Missing => refuse(
                    Refused::NotFound,
                    "The target is not in the current reading. Nothing was planned.".into(),
                ),
                DestructiveBlocked::Protected(blockers) => Refusal {
                    state: blockers,
                    ..refuse(
                        Refused::Conflict,
                        "The operation is blocked. Nothing was planned.".into(),
                    )
                },
                DestructiveBlocked::Read(what, error) => read_failed(what, error),
            };
            refusal.heading = format!("Review: {}", action.label());
            refusal
        })?;
    if let DestructiveAction::Dataset(name) = action {
        let listed = runner.run(Query::DatasetList).await;
        let datasets = dataset::list(listed.capture()).map_err(|e| read_failed("datasets", e))?;
        if share::exported(&runner.share_files().await, &datasets, name) {
            return Err(Refusal {
                heading: format!("Review: {}", action.label()),
                reason: Some(Reason::Shared),
                ..refuse(
                    Refused::Conflict,
                    format!("Zino shares {name}. Remove its share first. Nothing was planned."),
                )
            });
        }
    }
    Ok(Work::Destructive(plan))
}

pub(super) fn effect(plan: &Destructive) -> Vec<String> {
    let mut lines = match &plan.action {
        DestructiveAction::Dataset(name) => {
            vec![format!("Remove dataset and its live data: {name}")]
        }
        DestructiveAction::Rollback(name) => vec![format!("Revert live data to: {name}")],
        DestructiveAction::Snapshots { .. } | DestructiveAction::Selection(_) => Vec::new(),
    };
    lines.extend(
        plan.snapshots
            .iter()
            .map(|t| format!("Remove snapshot: {}", t.name)),
    );
    if let Some(bytes) = plan.reclaim {
        lines.push(format!(
            "Estimated space reclaimed: {} ({bytes} bytes)",
            iec(bytes)
        ));
    } else if matches!(plan.action, DestructiveAction::Dataset(_)) {
        lines.push("OpenZFS did not provide a reclaim estimate for this dataset.".into());
    }
    lines
}

/// The policy for snapshots that outlives its dataset, since Zino changes no schedule on the side.
pub(super) async fn policy(runner: &impl Runner, plan: &Destructive) -> Option<String> {
    let DestructiveAction::Dataset(name) = &plan.action else {
        return None;
    };
    let config = runner.snapshots().await.config.ok()??;
    Policies::read(&config)?.get(name)?;
    Some(format!(
        "The snapshot policy of {name} stays and then shows the dataset as missing. End it under Schedules."
    ))
}

/// What a rollback leaves alone, because clients of a tree may expect all of it to go back.
pub(super) async fn children(runner: &impl Runner, plan: &Destructive) -> Option<String> {
    if !matches!(plan.action, DestructiveAction::Rollback(_)) {
        return None;
    }
    let name = &plan.dataset.name;
    let listed = runner.run(Query::DatasetList).await;
    let Ok(datasets) = dataset::list(listed.capture()) else {
        return Some(format!("Datasets below {name} are not rolled back."));
    };
    let below = datasets
        .keys()
        .filter(|other| in_subtree(other, name) && *other != name);
    let below: Vec<_> = below.map(String::as_str).collect();
    let (shown, more) = below.split_at(below.len().min(5));
    let shown = shown.join(", ");
    match (below.is_empty(), more.len()) {
        (true, _) => None,
        (_, 0) => Some(format!(
            "Not rolled back, because they are datasets of their own: {shown}."
        )),
        (_, more) => Some(format!(
            "Not rolled back, because they are datasets of their own: {shown} and {more} more."
        )),
    }
}

pub(super) fn explain(plan: &Destructive) -> String {
    match plan.action {
        DestructiveAction::Rollback(_) => "Data written after the selected snapshot will be lost. Open files may still see the old contents. To keep the present data, restore single files or clone the snapshot instead.".into(),
        _ => "The listed data will be permanently removed. Review all affected names before applying.".into(),
    }
}
