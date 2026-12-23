//! Every user-facing explanation of a failed reading or a refused change, for
//! the browser and the terminal.
//!
//! Each problem has a stable code that the web pages render as `data-reason`,
//! so tests and scripts need not match prose. Never include raw command output.

use crate::preview::{Refused, listed};
use crate::workflow::{Access, PassphraseProblem, Problem};
use zino_core::change::{FileAction, Job, JobResult, JobStep};
use zino_core::dataset::Source;
use zino_core::format::quote;
use zino_core::reason::Reason;
use zino_core::task::Outcome;
use zino_core::zpool::ReadError;

/// Which kind of operation a message is about; some reasons read differently per kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Maintenance,
    /// A dataset change not yet planned.
    Dataset,
    Create,
    Clone,
    Key,
    Destructive,
    Snapshot,
    Property,
    Restore,
    Compare,
    Files,
}

/// The stable code of a helper reason, as it appears on the wire.
pub(crate) fn reason_code(reason: Reason) -> &'static str {
    match reason {
        Reason::WrongPeer => "wrong_peer",
        Reason::BadRequest => "bad_request",
        Reason::UnsupportedVersion => "unsupported_version",
        Reason::UnknownOperation => "unknown_operation",
        Reason::ReadOnly => "read_only",
        Reason::InvalidPool => "invalid_pool",
        Reason::UnknownPool => "unknown_pool",
        Reason::IdentityChanged => "identity_changed",
        Reason::Stale => "stale",
        Reason::NotAllowed => "not_allowed",
        Reason::StatusFailed => "status_failed",
        Reason::OutputLimit => "output_limit",
        Reason::UnsafeFile => "unsafe_file",
        Reason::FileTooLarge => "file_too_large",
        Reason::NoSpace => "no_space",
        Reason::DestinationExists => "destination_exists",
        Reason::RestoreTimeout => "restore_timeout",
        Reason::RestoreFailed => "restore_failed",
        Reason::CommandFailed => "command_failed",
        Reason::UnsafeKeyFile => "unsafe_key_file",
        Reason::KeyUnchanged => "key_unchanged",
        Reason::KeyPartlyApplied => "key_partly_applied",
        Reason::ScopeChanged => "scope_changed",
        Reason::NotGranted => "not_granted",
        Reason::Exists => "exists",
        Reason::Unverified => "unverified",
        Reason::Unsupported => "unsupported",
        Reason::Busy => "busy",
        Reason::LockFailed => "lock_failed",
        Reason::TimedOut => "timed_out",
        Reason::TargetNotWritable => "target_not_writable",
        Reason::JobRunning => "job_running",
        Reason::EarlierHelper => "earlier_helper",
        Reason::InUse => "in_use",
        Reason::CopyFailed => "copy_failed",
        Reason::CopyDiffers => "copy_differs",
        Reason::PartlySwapped => "partly_swapped",
        Reason::NotRestored => "not_restored",
        Reason::NotShared => "not_shared",
    }
}

/// What a helper refusal or failure means for the operator.
pub(crate) fn reason(reason: Reason, kind: Kind) -> &'static str {
    use Kind::*;
    match (reason, kind) {
        (Reason::Stale, Maintenance) => "The pool changed after the preview. Nothing ran.",
        (Reason::Stale, Compare) => {
            "The filesystem or its snapshots changed. Refresh and compare again."
        }
        (Reason::Stale, _) => {
            "The dataset changed after the preview. Nothing ran. Review it again."
        }
        (Reason::Unsupported, Compare) => "Compare snapshots on a mounted filesystem.",
        (Reason::StatusFailed, Compare) => "Could not read the native comparison.",
        (Reason::TimedOut, Compare) => {
            "The native comparison took too long. Choose closer snapshots."
        }
        (Reason::CommandFailed, Maintenance) => {
            "zpool reported a failure. Check the observed state below."
        }
        (Reason::CommandFailed, Create | Clone) => {
            "zfs reported a failure. Check whether the dataset exists before trying again."
        }
        (Reason::CommandFailed, Key) => {
            "OpenZFS reported a failure. Check the key and mount state before trying again."
        }
        (Reason::CommandFailed, Destructive) => {
            "zfs reported a failure. Some data may already have changed. Check the dataset before trying again."
        }
        (Reason::CommandFailed, Files) => {
            "zfs reported a failure. The files are intact. Check the dataset before trying again."
        }
        (Reason::NoSpace, Files) => {
            "The space ran out. The files are intact, but not all of them were rewritten."
        }
        (Reason::UnsafeFile, Files) => {
            "The filesystem could not be opened at its mountpoint. Its path must not use symlinks."
        }
        (Reason::CommandFailed, _) => "zfs reported a failure. Check the state read afterwards.",
        (Reason::ReadOnly, _) => "The helper was started with --read-only and changes nothing.",
        (Reason::NotAllowed, _) => "The current state does not allow this operation. Nothing ran.",
        (Reason::UnknownPool | Reason::IdentityChanged, _) => {
            "The pool is no longer imported under this name and GUID. Nothing ran."
        }
        (Reason::StatusFailed, _) => "The helper could not read the native state. Nothing ran.",
        (Reason::OutputLimit, _) => {
            "The comparison exceeded the native output limit. Choose closer snapshots."
        }
        (Reason::UnsafeFile, _) => {
            "Could not safely open a regular file and its destination directory. Symlinks, mount crossings, and setuid or setgid files are refused."
        }
        (Reason::FileTooLarge, _) => "The source exceeds the 1 GiB restore limit.",
        (Reason::NoSpace, _) => {
            "The filesystem does not have enough available space to restore the file."
        }
        (Reason::DestinationExists, _) => "The destination already exists. It was not overwritten.",
        (Reason::RestoreTimeout, _) => {
            "Restore stopped before publication because its deadline expired or the client disconnected."
        }
        (Reason::RestoreFailed, _) => {
            "Could not stage, verify or publish the copy. No new file was published."
        }
        (Reason::NotGranted, _) => {
            "The running helper was not started with --datasets for this dataset, or with another one. Nothing ran."
        }
        (Reason::Exists, _) => "A dataset or snapshot with this name already exists. Nothing ran.",
        (Reason::Unverified, Kind::Maintenance) => {
            "The helper ran the command, but the pool's state could not be read afterwards. Check the pool and the task panel before trying again."
        }
        (Reason::Unverified, _) => {
            "The helper ran the command, but the result could not be read back. Check the dataset before retrying."
        }
        (Reason::Unsupported, _) => {
            "The pool, dataset type, a pool feature or a received or temporary value does not allow this change. Nothing ran."
        }
        (Reason::ScopeChanged, _) => {
            "The dataset granted to the helper was renamed, replaced or removed. Restart the helper. Nothing ran."
        }
        (Reason::UnsafeKeyFile, _) => {
            "The configured key file must be a root-owned regular file with mode 0400 or 0600, with 8 to 512 bytes and an optional final newline. Its path must not use symlinks. Nothing ran."
        }
        (Reason::KeyUnchanged, _) => {
            "OpenZFS refused the operation. The key and mount state did not change. Check the passphrase or whether the filesystem is busy."
        }
        (Reason::KeyPartlyApplied, _) => {
            "Only part of the key operation completed. Check whether the filesystem is mounted and whether its key is loaded before retrying."
        }
        (Reason::Busy, _) => {
            "An earlier native command is still running, perhaps from before the helper was restarted. Nothing ran. Check that change's result before trying again."
        }
        (Reason::LockFailed, _) => {
            "The helper could not open its write lock below /run/zino. Nothing ran. Restart the helper."
        }
        (Reason::TimedOut, _) => "The native reading took too long. Nothing ran.",
        (Reason::TargetNotWritable, _) => {
            "Your account cannot create files in the target directory. The helper restores only where you could write yourself. Nothing was written."
        }
        (Reason::JobRunning, _) => {
            "Work on files is still running. Wait for it or stop it first. Nothing ran."
        }
        (Reason::EarlierHelper, _) => {
            "An earlier helper started this work, so this one cannot stop it. It ends on its own."
        }
        (Reason::InUse, _) => {
            "A program has a file open for writing. Stop it and try again. Nothing changed."
        }
        (Reason::CopyFailed, _) => {
            "rsync reported a failure. The original is unchanged. Destroy the unfinished copy before trying again."
        }
        (Reason::CopyDiffers, _) => {
            "The copy is not the same as the original, which is unchanged. Destroy the copy before trying again."
        }
        (Reason::PartlySwapped, _) => {
            "The swap stopped halfway. The original still exists. Check the names ending in -old and -new and what is mounted."
        }
        (Reason::NotRestored, _) => {
            "The original is unchanged but may still be read-only or not mounted."
        }
        (Reason::NotShared, _) => {
            "The dataset is in its place, but OpenZFS could not share it again. Run zfs share for it."
        }
        (Reason::WrongPeer, _) => "The helper serves a different account.",
        (
            Reason::BadRequest
            | Reason::UnsupportedVersion
            | Reason::UnknownOperation
            | Reason::InvalidPool,
            _,
        ) => {
            "The helper did not accept the request. Restart serve and the helper from the same Zino build."
        }
    }
}

/// The helper command that grants an operation of `kind` on `target`.
pub fn helper_command(kind: Kind, target: &str) -> String {
    match kind {
        Kind::Maintenance => "sudo zino helper".into(),
        _ => format!("sudo zino helper --datasets {}", quote(target)),
    }
}

/// Why the helper cannot take changes of `kind` on `target`, and which command would.
pub(crate) fn access(access: &Access, kind: Kind, target: &str) -> String {
    let start = helper_command(kind, target);
    match access {
        Access::ServeReadOnly => "serve runs with --read-only.".into(),
        Access::NotRunning if kind == Kind::Maintenance => format!(
            "No helper is running for your account. Start it in a second terminal with `{start}`, then preview again."
        ),
        Access::NotRunning => format!(
            "No helper is running for your account. To change this dataset, start `{start}` in a second terminal."
        ),
        Access::NoAnswer => "The helper did not answer.".into(),
        Access::Outdated => format!(
            "The running helper cannot change datasets. Restart it from the same Zino build with `{start}`."
        ),
        Access::HelperReadOnly => reason(Reason::ReadOnly, kind).into(),
        Access::Refused(refused) => reason(*refused, kind).into(),
        Access::MaintenanceOnly => format!(
            "The running helper allows only scrub and TRIM. Restart it with `{start}` to change this dataset."
        ),
        Access::Outside(grants) => format!(
            "The running helper allows changes only in {} and {} descendants.",
            grants.join(", "),
            if grants.len() == 1 { "its" } else { "their" }
        ),
        Access::NoScope => "The helper did not return its scope.".into(),
    }
}

fn access_code(access: &Access) -> &'static str {
    match access {
        Access::ServeReadOnly => "serve_read_only",
        Access::NotRunning => "helper_missing",
        Access::NoAnswer => "helper_silent",
        Access::Outdated => "helper_outdated",
        Access::HelperReadOnly => "read_only",
        Access::Refused(reason) => reason_code(*reason),
        Access::MaintenanceOnly => "maintenance_only",
        Access::Outside(_) => "outside_grant",
        Access::NoScope => "no_scope",
    }
}

fn planning_code(kind: Refused) -> &'static str {
    match kind {
        Refused::ReadFailed => "read_failed",
        Refused::NotFound => "not_found",
        Refused::Invalid => "invalid",
        Refused::Conflict => "conflict",
    }
}

/// How the task list reports an applied change.
pub(crate) fn outcome(
    result: Result<&(), &Problem>,
    kind: Kind,
    target: &str,
) -> (Outcome, String) {
    match result {
        Ok(()) => (Outcome::Completed, String::new()),
        Err(failure) => (
            match unanswered(failure) {
                true => Outcome::Unknown,
                false => Outcome::Failed,
            },
            problem(failure, kind, target),
        ),
    }
}

fn unanswered(problem: &Problem) -> bool {
    match problem {
        // The command ran, but nobody saw its result.
        Problem::UnknownOutcome | Problem::Helper(Reason::Unverified) => true,
        Problem::Partial { cause, .. } => unanswered(cause),
        _ => false,
    }
}

/// The text of a problem with an operation of `kind` on `target`.
pub(crate) fn problem(problem: &Problem, kind: Kind, target: &str) -> String {
    match problem {
        Problem::Access(denied) => access(denied, kind, target),
        Problem::Planning(refusal) => refusal.problem.clone(),
        Problem::OutsideGrant(grant) => {
            format!("The target must be inside {grant}. Nothing was planned.")
        }
        Problem::TooLarge => "The plan names too many datasets or files for one request. Choose a smaller subtree or shorter names. Nothing was planned.".into(),
        Problem::RequestTooLarge => "The request is too large. Nothing ran.".into(),
        Problem::NoPlan => "Could not create a plan. Nothing was planned.".into(),
        Problem::Expired => "The preview is older than two minutes. Nothing ran.".into(),
        Problem::Missing => "This plan was already applied, belongs to another session or no longer exists. Nothing ran.".into(),
        Problem::JobEnded => "This work is not running any more.".into(),
        Problem::Unconfirmed => "The typed name did not match. Nothing ran. Review the plan and type the name again.".into(),
        Problem::Passphrase(wrong) => match wrong {
            PassphraseProblem::Unexpected => "This plan does not accept a passphrase. Nothing ran.",
            PassphraseProblem::Repeated => "This plan accepts one passphrase. Nothing ran.",
            PassphraseProblem::Mismatch => {
                "The passphrases did not match. Nothing ran. Review the operation again."
            }
            PassphraseProblem::Invalid => {
                "Use a passphrase of 8 to 512 bytes with no control characters. Nothing ran. Review the operation again."
            }
        }
        .into(),
        Problem::Changed(Some(refusal)) => refusal
            .problem
            .replace("Nothing was planned.", "Nothing ran."),
        Problem::Changed(None) => reason(Reason::Stale, kind).into(),
        Problem::Helper(refused) => reason(*refused, kind).into(),
        Problem::NotRunning => "No helper is running for your account. Nothing ran.".into(),
        Problem::UnknownOutcome if kind == Kind::Maintenance => "The helper stopped or did not answer within two minutes; the outcome is unknown. Check the pool and the task panel before trying again.".into(),
        Problem::Partial { done, failed, skipped, cause } => {
            let unknown = unanswered(cause);
            let cause = self::problem(cause, kind, target).replace(" Nothing ran.", "");
            let before = match done.as_slice() {
                [] => String::new(),
                done => format!("Changed: {}. ", listed(done)),
            };
            let what = match unknown {
                true => format!("The outcome of {failed} is unknown"),
                false => format!("{failed} failed"),
            };
            let rest = match skipped.as_slice() {
                [] => String::new(),
                skipped => format!(" Not tried: {}.", listed(skipped)),
            };
            format!("{before}{what}: {cause}{rest}")
        }
        Problem::UnknownOutcome => "The helper stopped or did not answer within two minutes. The change may still be running; its outcome is unknown. Check the dataset before trying again.".into(),
    }
}

/// The stable code of a problem, rendered as `data-reason`.
pub(crate) fn problem_code(problem: &Problem) -> &'static str {
    match problem {
        Problem::Access(denied) => access_code(denied),
        Problem::Planning(refusal) => refusal
            .reason
            .map_or(planning_code(refusal.kind), reason_code),
        Problem::OutsideGrant(_) => "outside_grant",
        Problem::TooLarge | Problem::RequestTooLarge => "too_large",
        Problem::NoPlan => "no_plan",
        Problem::Expired => "expired",
        Problem::Missing => "plan_missing",
        Problem::Unconfirmed => "name_mismatch",
        Problem::JobEnded => "job_ended",
        Problem::Passphrase(wrong) => match wrong {
            PassphraseProblem::Unexpected => "passphrase_unexpected",
            PassphraseProblem::Repeated => "passphrase_repeated",
            PassphraseProblem::Mismatch => "passphrase_mismatch",
            PassphraseProblem::Invalid => "passphrase_invalid",
        },
        Problem::Changed(_) => "changed",
        Problem::Helper(refused) => reason_code(*refused),
        Problem::NotRunning => "helper_missing",
        Problem::UnknownOutcome => "unknown_outcome",
        Problem::Partial { cause, .. } => problem_code(cause),
    }
}

/// What a running job does, for a page that does not follow its steps.
pub(crate) fn at_work(action: &FileAction) -> &'static str {
    match action {
        FileAction::Rewrite => "Existing files are being rewritten.",
        FileAction::Recordsize(_) => "Existing files are being copied to a new record size.",
    }
}

/// How far a job is or how it ended.
pub(crate) fn job(job: &Job) -> (Outcome, String) {
    let name = &job.work.dataset.name;
    let copying = matches!(job.work.action, FileAction::Recordsize(_));
    let (copy, original) = (job.work.copy(), job.work.original());
    let Some(result) = job.result else {
        let step = match job.step {
            JobStep::Preparing => "Preparing".into(),
            JobStep::Rewriting => "Rewriting files".into(),
            JobStep::Copying => format!("Copying files to {copy}"),
            JobStep::Comparing => format!("Comparing {copy} with the original"),
            JobStep::Waiting => format!("Waiting until no program uses {name}"),
            JobStep::Swapping => "Swapping the names".into(),
        };
        return (Outcome::Running, step);
    };
    match result {
        JobResult::Done if copying => (
            Outcome::Completed,
            format!("The original is kept as {original}. Destroy it once everything works."),
        ),
        JobResult::Done => (Outcome::Completed, String::new()),
        JobResult::Stopped if copying => (
            Outcome::Cancelled,
            format!("{name} is unchanged. Destroy {copy} before trying again."),
        ),
        JobResult::Stopped => (
            Outcome::Cancelled,
            "Files that were already rewritten stay that way.".into(),
        ),
        JobResult::Failed(Reason::Stale) if copying => (
            Outcome::Failed,
            format!(
                "{name} changed during the work, so it was not replaced. Destroy {copy}, if it exists, before trying again."
            ),
        ),
        JobResult::Failed(why) => (Outcome::Failed, reason(why, Kind::Files).into()),
        JobResult::Unknown if job.step == JobStep::Swapping => (
            Outcome::Unknown,
            format!(
                "The helper stopped while swapping the names. No data was removed. Check which of {name}, {copy} and {original} exist and whether {name} is mounted."
            ),
        ),
        JobResult::Unknown if copying => (
            Outcome::Unknown,
            format!(
                "The helper stopped before the end. No data was removed, but {name} can still be read-only. `sudo zfs mount -o remount,rw {}` changes that.",
                quote(name)
            ),
        ),
        JobResult::Unknown => (
            Outcome::Unknown,
            "The helper stopped before the end. The files are intact.".into(),
        ),
    }
}

/// The short name of a failed reading.
pub fn describe(error: ReadError) -> String {
    serde_json::to_value(error)
        .ok()
        .and_then(|v| v.as_str().map(|s| s.replace('_', " ")))
        .unwrap_or_else(|| "unknown error".into())
}

/// Why there are no SMART values, for the page of a disk.
pub(crate) fn no_smart(access: &Access) -> String {
    let start = "sudo zino helper";
    match access {
        Access::ServeReadOnly => {
            "SMART values come from the helper, which Zino does not use with --read-only.".into()
        }
        Access::NotRunning => {
            format!("SMART values need root. Start `{start}` in a second terminal, then refresh.")
        }
        Access::Outdated => format!(
            "The running helper cannot read SMART values. Restart it from the same Zino build with `{start}`."
        ),
        Access::Refused(Reason::TimedOut) => "The disk did not answer within 10 seconds.".into(),
        _ => "The helper could not read SMART values.".into(),
    }
}

/// What an operator can do about each failure. Never includes raw command output.
pub fn explain(error: ReadError) -> &'static str {
    match error {
        ReadError::Denied => {
            "The account running Zino cannot open /dev/zfs. Zino never retries as root."
        }
        ReadError::Unavailable => "The OpenZFS tool or its output is not available on this host.",
        ReadError::UnsupportedOption => {
            "This OpenZFS release does not offer the JSON output or a property of the query."
        }
        ReadError::UnsupportedVersion => {
            "The JSON output version is not one Zino has been tested with."
        }
        ReadError::TimedOut => "The query took longer than 10 seconds and was stopped.",
        ReadError::Truncated => "The output exceeded the 4 MiB limit.",
        ReadError::InvalidOutput => "The output could not be decoded.",
        ReadError::InconsistentIdentity => {
            "The readings disagreed on names or GUIDs, probably because of a concurrent change. Refresh to try again."
        }
        ReadError::UnconfirmedEmpty => "An empty pool list could not be confirmed.",
        ReadError::CommandFailed => "The query failed.",
    }
}

/// Where a property value comes from.
pub(crate) fn source(source: &Source) -> String {
    match source {
        Source::Local => "Local".into(),
        Source::Inherited(from) => format!("Inherited from {from}"),
        Source::Default => "Default".into(),
        Source::Received => "Received".into(),
        Source::Temporary => "Temporary".into(),
        Source::None => "\u{2014}".into(),
        Source::Other(kind) => kind.to_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_step_is_not_called_failed() {
        let partial = Problem::Partial {
            done: vec!["atime"],
            failed: "quota",
            skipped: vec!["sync"],
            cause: Box::new(Problem::UnknownOutcome),
        };
        let (state, note) = outcome(Err(&partial), Kind::Property, "tank");
        assert_eq!(state, Outcome::Unknown);
        assert!(note.starts_with("Changed: atime. The outcome of quota is unknown: "));
        assert!(note.ends_with("Not tried: sync.") && !note.contains("failed"));
    }

    #[test]
    fn a_change_nobody_confirmed_is_unknown_and_not_failed() {
        let told = |problem| outcome(Err(&problem), Kind::Snapshot, "tank").0;
        assert_eq!(told(Problem::UnknownOutcome), Outcome::Unknown);
        assert_eq!(told(Problem::Helper(Reason::Unverified)), Outcome::Unknown);
        assert_eq!(
            told(Problem::Helper(Reason::CommandFailed)),
            Outcome::Failed
        );
    }

    #[test]
    fn reason_codes_match_the_wire_names() {
        // Keep this list complete; `reason_code` itself is checked for exhaustiveness.
        for reason in [
            Reason::WrongPeer,
            Reason::BadRequest,
            Reason::UnsupportedVersion,
            Reason::UnknownOperation,
            Reason::ReadOnly,
            Reason::InvalidPool,
            Reason::UnknownPool,
            Reason::IdentityChanged,
            Reason::Stale,
            Reason::NotAllowed,
            Reason::StatusFailed,
            Reason::OutputLimit,
            Reason::UnsafeFile,
            Reason::FileTooLarge,
            Reason::NoSpace,
            Reason::DestinationExists,
            Reason::RestoreTimeout,
            Reason::RestoreFailed,
            Reason::CommandFailed,
            Reason::UnsafeKeyFile,
            Reason::KeyUnchanged,
            Reason::KeyPartlyApplied,
            Reason::ScopeChanged,
            Reason::NotGranted,
            Reason::Exists,
            Reason::Unverified,
            Reason::Unsupported,
            Reason::Busy,
            Reason::LockFailed,
            Reason::TimedOut,
            Reason::TargetNotWritable,
            Reason::JobRunning,
            Reason::EarlierHelper,
            Reason::InUse,
            Reason::CopyFailed,
            Reason::CopyDiffers,
            Reason::PartlySwapped,
            Reason::NotRestored,
            Reason::NotShared,
        ] {
            assert_eq!(
                serde_json::to_value(reason).unwrap(),
                reason_code(reason),
                "{reason:?}"
            );
        }
    }
}
