//! Unprivileged preview of a new mountpoint. Only the helper can look at the directory itself.

use super::{Refusal, Refused, Work, missing, read_failed, refuse};
use zino_core::change::{MountBlocked, MountpointChange};
use zino_core::dataset;
use zino_core::query::{Query, Runner};
use zino_core::reason::Reason;
use zino_core::share;

pub(crate) async fn preview(
    runner: &impl Runner,
    dataset: &str,
    path: Option<&str>,
) -> Result<Work, Refusal> {
    let listed = dataset::list(runner.run(Query::DatasetList).await.capture())
        .map_err(|e| read_failed("datasets", e))?;
    let plan = MountpointChange::inspect(&listed, dataset, path).map_err(|why| match why {
        MountBlocked::Missing => missing(dataset),
        why => blocked(why),
    })?;
    let files = runner.share_files().await;
    let names = plan.moves.iter().map(|m| m.dataset.name.as_str());
    let shared: Vec<_> = names
        .filter(|name| share::exported(&files, &listed, name))
        .collect();
    if !shared.is_empty() {
        let shared = super::listed(&shared);
        return Err(Refusal {
            reason: Some(Reason::Shared),
            ..refuse(
                Refused::Conflict,
                format!("Zino shares {shared}. Remove the share first. Nothing was planned."),
            )
        });
    }
    Ok(Work::Mountpoint(plan))
}

pub(super) fn blocked(why: MountBlocked) -> Refusal {
    let (kind, text) = match why {
        MountBlocked::Path(text) => (Refused::Invalid, text.to_owned()),
        MountBlocked::Missing => (
            Refused::NotFound,
            "The dataset is not in the current reading.".into(),
        ),
        MountBlocked::NotMounted => (
            Refused::Conflict,
            "Only a mounted filesystem can move.".into(),
        ),
        MountBlocked::System => (
            Refused::Conflict,
            "It is mounted in a directory of the system.".into(),
        ),
        MountBlocked::NoParent => (
            Refused::Conflict,
            "The parent has no mountpoint to inherit.".into(),
        ),
        MountBlocked::Unchanged => (Refused::Conflict, "It is mounted there already.".into()),
        MountBlocked::Taken { path, dataset } => (
            Refused::Conflict,
            format!("{path} is the mountpoint of {dataset}."),
        ),
    };
    refuse(kind, format!("{text} Nothing was planned."))
}

/// What moves, the filesystem itself first.
pub(super) fn effect(plan: &MountpointChange) -> Vec<String> {
    let lines = plan.moves.iter().map(|m| {
        let locked = if m.mounted { "" } else { " (not mounted)" };
        format!("{}: {} \u{2192} {}{locked}", m.dataset.name, m.from, m.to)
    });
    lines.collect()
}
