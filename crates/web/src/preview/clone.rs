//! Unprivileged clone preview and refusal messages.

use super::{Refusal, Refused, Work, read_failed, refuse};
use zino_core::change::{CloneBlocked, CloneSnapshot};
use zino_core::query::Runner;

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
