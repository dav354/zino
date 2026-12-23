//! Unprivileged review of work on existing files (ADR 0043).

use super::{Refusal, Refused, missing, read_failed, refuse, shell};
use zino_core::change::{FileAction, FileWork, FilesBlocked, PlannedFiles, rewrite_args};
use zino_core::format::{iec, quote, size};
use zino_core::query::Runner;

/// Planned work and the state the operator should know about.
#[derive(Clone, PartialEq, Eq)]
pub struct FilesReview {
    pub(crate) work: FileWork,
    record_size: u64,
    referenced: u64,
    available: u64,
    snapshots: u64,
    commands: String,
}

pub(crate) async fn preview(
    runner: &impl Runner,
    name: &str,
    action: &FileAction,
    grant: &str,
) -> Result<FilesReview, Refusal> {
    FileWork::inspect(|query| runner.run(query), name, action, grant)
        .await
        .map(|planned| {
            let bytes = |name| planned.source.bytes(name).unwrap_or_default();
            FilesReview {
                record_size: bytes("recordsize"),
                referenced: bytes("referenced"),
                available: bytes("available"),
                snapshots: bytes("usedbysnapshots"),
                commands: commands(&planned),
                work: planned.work,
            }
        })
        .map_err(|why| match why {
            FilesBlocked::Read(what, error) => read_failed(what, error),
            FilesBlocked::Missing => missing(name),
            FilesBlocked::State(why) => {
                refuse(Refused::Conflict, format!("{why} Nothing was planned."))
            }
        })
}

/// The commands that matter, in order. The directory of the copy is only known later.
fn commands(planned: &PlannedFiles) -> String {
    let at = planned.mountpoint();
    let name = &planned.work.dataset.name;
    let zfs = |args: &[&str]| shell(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>());
    if planned.work.action == FileAction::Rewrite {
        return zfs(&rewrite_args(planned.work.physical, at));
    }
    let (copy, original) = (planned.work.copy(), planned.work.original());
    [
        zfs(&["mount", "-o", "remount,ro", "--", name]),
        shell(&planned.create("<private directory>")),
        format!(
            "/usr/bin/rsync -aHAXSx --numeric-ids {} '<private directory>'",
            quote(&format!("{}/", at.trim_end_matches('/')))
        ),
        zfs(&["rename", "--", name, &original]),
        zfs(&["rename", "--", &copy, name]),
    ]
    .join("\n")
}

pub(crate) fn label(work: &FileWork) -> String {
    let name = &work.dataset.name;
    match &work.action {
        FileAction::Rewrite => format!("rewrite the files of {name}"),
        FileAction::Recordsize(bytes) => {
            format!(
                "change the record size of {name} and its files to {}",
                shown(bytes)
            )
        }
    }
}

fn shown(bytes: &str) -> String {
    bytes.parse().map_or_else(|_| bytes.into(), size)
}

impl FilesReview {
    pub(super) fn commands(&self) -> &str {
        &self.commands
    }

    pub(super) fn effect(&self) -> Vec<String> {
        let mut lines = vec![
            format!("Files: {}", iec(self.referenced)),
            format!("Available: {}", iec(self.available)),
        ];
        match &self.work.action {
            FileAction::Rewrite if self.snapshots > 0 => lines.push(format!(
                "Snapshots exist, so this can take up to {} more space",
                iec(self.referenced)
            )),
            FileAction::Rewrite => {}
            FileAction::Recordsize(bytes) => {
                let name = &self.work.dataset.name;
                lines.insert(
                    0,
                    format!("Record size: {} → {}", size(self.record_size), shown(bytes)),
                );
                lines.push(format!("New files: {name}, first as {}", self.work.copy()));
                lines.push(format!(
                    "Kept with its snapshots: {}, until you destroy it",
                    self.work.original()
                ));
            }
        }
        lines
    }

    pub(super) fn explain(&self) -> &'static str {
        match self.work.action {
            FileAction::Rewrite => {
                "OpenZFS writes every file again, so that existing files get the current compression. Their contents, times and record size stay the same. This runs in the background and can take hours."
            }
            FileAction::Recordsize(_) => {
                "Zino copies every file to a new dataset with the new record size, compares both and then swaps the names. This runs in the background and can take hours."
            }
        }
    }

    pub(super) fn warning(&self) -> &'static str {
        match self.work.action {
            FileAction::Rewrite if self.work.physical => {
                "Incremental backups skip the rewritten files, so files already in a backup keep their old compression there. Snapshots keep the old data until they are destroyed."
            }
            FileAction::Rewrite => {
                "The next incremental backup sends every rewritten file again. Snapshots keep the old data until they are destroyed."
            }
            FileAction::Recordsize(_) => {
                "The dataset is read-only until the copy is done, and the swap waits until no program uses it. Snapshots, quotas of single users and rights given with zfs allow stay with the original. Incremental backups have to start anew."
            }
        }
    }
}
