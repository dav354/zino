//! Unprivileged review of work on existing files (ADR 0043).

use super::{Refusal, Refused, command, missing, read_failed, refuse, shell};
use zino_core::change::{
    FileAction, FileWork, FilesBlocked, PlannedFiles, Snapshot, rewrite_args, rsync_args,
};
use zino_core::format::{iec, quote, size};
use zino_core::query::{RSYNC, Runner};

/// Planned work and the state the operator should know about.
#[derive(Clone, PartialEq, Eq)]
pub struct FilesReview {
    pub(crate) work: FileWork,
    /// Taken before the work starts.
    pub(crate) snapshot: Option<Snapshot>,
    /// Who gets which access, for new permissions.
    pub(crate) access: String,
    referenced: u64,
    available: u64,
    snapshots: u64,
    commands: Option<String>,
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
                referenced: bytes("referenced"),
                available: bytes("available"),
                snapshots: bytes("usedbysnapshots"),
                commands: commands(&planned),
                work: planned.work,
                snapshot: None,
                access: String::new(),
            }
        })
        .map_err(|why| match why {
            FilesBlocked::Read(what, error) => read_failed(what, error),
            FilesBlocked::Missing => missing(name),
            FilesBlocked::Unmounted => refuse(
                Refused::Conflict,
                format!(
                    "The filesystem is not mounted. Mount it first with `zfs mount {}` as root. Nothing was planned.",
                    quote(name)
                ),
            ),
            FilesBlocked::State(why) => {
                refuse(Refused::Conflict, format!("{why} Nothing was planned."))
            }
        })
}

/// The commands that matter, in order. The directory of the copy is only known later.
fn commands(planned: &PlannedFiles) -> Option<String> {
    let at = planned.mountpoint();
    let name = &planned.work.dataset.name;
    match planned.work.action {
        FileAction::Rewrite => return Some(shell(&rewrite_args(planned.work.physical, at))),
        // The helper does this itself, without a native command.
        FileAction::Permissions(_) => return None,
        FileAction::Recordsize(_) => {}
    }
    let (copy, original) = (planned.work.copy(), planned.work.original());
    let from = format!("{}/", at.trim_end_matches('/'));
    let lines = [
        shell(&["mount", "-o", "remount,ro", "--", name]),
        shell(&planned.create("<private directory>")),
        command(RSYNC, &rsync_args(false, &from, "<private directory>/")),
        shell(&["mount", "-o", "remount,ro", "--", &copy]),
        command(RSYNC, &rsync_args(true, &from, "<private directory>/")),
        shell(&["rename", "--", name, &original]),
        shell(&["rename", "--", &copy, name]),
    ];
    Some(lines.join("\n"))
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
        FileAction::Permissions(_) => format!("change the permissions of all files in {name}"),
    }
}

pub(super) fn shown(bytes: &str) -> String {
    bytes.parse().map_or_else(|_| bytes.into(), size)
}

impl FilesReview {
    pub(super) fn commands(&self) -> Option<String> {
        let snapshot = self.snapshot.as_ref().map(|plan| shell(&plan.args()));
        snapshot.or_else(|| self.commands.clone())
    }

    pub(super) fn effect(&self) -> Vec<String> {
        if let FileAction::Permissions(_) = self.work.action {
            let snapshot = self.snapshot.as_ref().map(Snapshot::names);
            let lines = [format!("Access: {}", self.access)].into_iter();
            let first = snapshot.into_iter().flatten();
            return lines
                .chain(first.map(|name| format!("Snapshot first: {name}")))
                .collect();
        }
        let mut lines = vec![
            format!("Files: {}", iec(self.referenced)),
            format!("Available: {}", iec(self.available)),
        ];
        match &self.work.action {
            FileAction::Rewrite if self.snapshots > 0 => lines.push(format!(
                "Snapshots exist, so this can take up to {} more space",
                iec(self.referenced)
            )),
            FileAction::Rewrite | FileAction::Permissions(_) => {}
            FileAction::Recordsize(bytes) => {
                let name = &self.work.dataset.name;
                lines.insert(
                    0,
                    format!(
                        "Record size: {} → {}",
                        self.work.copy_from.map_or_else(|| "unknown".into(), size),
                        shown(bytes)
                    ),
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
            FileAction::Permissions(_) => {
                "Every file and directory gets the access of the top directory and keeps its owner. Only files that can be run now stay executable. Links and mounted children stay as they are. This runs in the background."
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
                "The dataset is read-only until the copy is done, and the swap waits until no program uses it. Snapshots, quotas of single users and projects, file flags set with chattr and rights given with zfs allow stay with the original. Incremental backups have to start anew."
            }
            FileAction::Permissions(_) if self.snapshot.is_some() => {
                "This cannot be undone. Only the snapshot still has the former permissions."
            }
            FileAction::Permissions(_) => {
                "This cannot be undone, and nothing keeps the former permissions."
            }
        }
    }
}
