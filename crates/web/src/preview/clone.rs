//! Unprivileged clone preview, its warning and refusal messages.

use super::{Refusal, Refused, Work, listed, read_failed, refuse};
use zino_core::change::{CloneBlocked, CloneSnapshot};
use zino_core::dataset;
use zino_core::query::{Query, Runner};

pub(crate) async fn clone_snapshot(
    runner: &impl Runner,
    snapshot: &str,
    name: &str,
) -> Result<Work, Refusal> {
    CloneSnapshot::inspect(|query| runner.run(query), snapshot, name)
        .await
        .map(Work::Clone)
        .map_err(|why| {
            let (kind, message) = match why {
                CloneBlocked::Invalid => (Refused::Invalid, "Use a full snapshot name and a valid target below a filesystem in the same pool."),
                CloneBlocked::MissingSource => (Refused::NotFound, "The source snapshot is not in the current reading."),
                CloneBlocked::MissingParent => (Refused::NotFound, "The target parent is not in the current reading."),
                CloneBlocked::ParentVolume => (Refused::Conflict, "A volume cannot have children."),
                CloneBlocked::Occupied => (Refused::Conflict, "A dataset already exists at the target name."),
                CloneBlocked::Read(what, error) => return read_failed(what, error),
            };
            refuse(kind, format!("{message} Nothing was planned."))
        })
}

/// A clone takes no properties from its source, also not those that keep files of clients from
/// carrying rights on this host.
pub(super) async fn warning(
    runner: &impl Runner,
    plan: &CloneSnapshot,
) -> Result<Option<String>, Refusal> {
    let read = async |name: &str| {
        let run = runner.run(Query::AllProperties(name.into())).await;
        dataset::all_properties(run.capture(), name)
            .map_err(|e| read_failed("dataset properties", e))
    };
    let (source, parent) = (&plan.source.name, &plan.parent.name);
    let (from, to) = (read(source).await?, read(parent).await?);
    let lost: Vec<_> = ["setuid=off", "devices=off"]
        .into_iter()
        .filter(|protection| {
            let name = protection.trim_end_matches("=off");
            from.value(name) == Some("off") && to.value(name) != Some("off")
        })
        .collect();
    Ok((!lost.is_empty()).then(|| {
        let lost = listed(&lost);
        format!("{source} has {lost}, but the clone inherits from {parent} and has not. Files that clients stored can then carry rights on this host.")
    }))
}
