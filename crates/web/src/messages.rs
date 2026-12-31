//! Every user-facing explanation of a failed reading or a refused change, for
//! the browser and the terminal.
//!
//! Each problem has a stable code that the web pages render as `data-reason`,
//! so tests and scripts need not match prose. Never include raw command output.
//!
//! `preview` and `workflow` take their words from here; [`problem`] words what they return.

pub(crate) mod problem;

use zino_core::calendar;
use zino_core::change::{FileAction, Job, JobResult, JobStep};
use zino_core::dataset::Source;
use zino_core::format::quote;
use zino_core::reason::Reason;
use zino_core::task::Outcome;
use zino_core::zpool::ReadError;

/// For every parameter except the limits of the ARC.
pub(crate) const PARAMETER_RISK: &str =
    "A wrong value can slow the host down or keep it from starting.";

/// Which kind of operation a message is about; some reasons read differently per kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Maintenance,
    /// A dataset change not yet planned.
    Dataset,
    Create,
    Clone,
    Key,
    Mountpoint,
    Destructive,
    Snapshot,
    Property,
    Restore,
    Compare,
    Files,
    Shares,
    /// The NFS server itself.
    Nfs,
    /// Who can sign in over SMB.
    Accounts,
    /// Linux accounts and groups.
    People,
    /// Parameters of the ZFS module.
    Parameters,
    /// When pools are maintained.
    Schedules,
    /// Which features a pool has.
    Upgrade,
    /// How Zino looks for one person.
    Settings,
    /// The same for a person without a Linux account, whose file Zino keeps itself.
    Kept,
}

/// What a helper refusal or failure means for the operator.
pub(crate) fn reason(reason: Reason, kind: Kind) -> &'static str {
    use Kind::*;
    match (reason, kind) {
        (Reason::Stale, Settings | Kept) => {
            "The file changed since this page was read. Nothing was saved. These are the present settings."
        }
        (Reason::Busy, Settings) => "Zino still waits for your home directory. Nothing was saved.",
        (Reason::TimedOut, Settings) => {
            "Your home directory does not answer. The setting may still be saved later."
        }
        (Reason::TimedOut, Kept) => {
            "The state directory of Zino does not answer. The setting may still be saved later."
        }
        (Reason::SettingsUnreachable, Kept) => {
            "Zino cannot read or write the file with your settings in its state directory. Nothing was saved."
        }
        (Reason::SettingsUnclear, Kept) => {
            "Zino cannot change the file with your settings without losing something in it. Nothing was saved. An administrator of the host has to correct or remove it."
        }
        (Reason::Stale, Maintenance) => "The pool changed after the preview. Nothing ran.",
        (Reason::Stale, Compare) => {
            "The filesystem or its snapshots changed. Refresh and compare again."
        }
        (Reason::Stale, Shares | Nfs) => {
            "The shares or their filesystems changed after the preview. Nothing ran. Review it again."
        }
        (Reason::Stale, Accounts | People) => {
            "The account changed after the preview. Nothing ran. Review it again."
        }
        (Reason::Stale, Parameters) => {
            "The parameters or the files that set them changed after the preview. Nothing ran. Review it again."
        }
        (Reason::Stale, Schedules) => {
            "The schedules of this pool changed after the preview. Nothing ran. Review it again."
        }
        (Reason::Stale, Upgrade) => {
            "The pool or what the host says about its features changed after the preview. Nothing ran. Review it again."
        }
        (Reason::CommandFailed, Upgrade) => {
            "`zpool` reported a failure. It enables one feature after the other, so some can be enabled already."
        }
        (Reason::Unverified, Upgrade) => {
            "The helper ran the command, but the pool does not show every feature as enabled, or could not be read. Check its features before trying again."
        }
        (Reason::UnknownPool, Schedules) => "The pool is not imported. Nothing ran.",
        (Reason::Unsupported, Schedules) => "No disk of this pool supports TRIM. Nothing ran.",
        (Reason::StatusFailed, Schedules) => {
            "The helper could not read the schedules. Nothing ran."
        }
        (Reason::NotAllowed, Parameters) => {
            "The helper does not accept one of these values. Nothing ran."
        }
        (Reason::StatusFailed, Parameters) => {
            "The helper could not read the parameters. Nothing ran."
        }
        (Reason::NotAllowed, Nfs) => "The NFS server is not running. Nothing ran.",
        (Reason::SettingsRefused, _) => {
            "The NFS server does not run with the new settings. The former ones are back."
        }
        (Reason::SharesNotRestored, Nfs) => {
            "The NFS server does not run with the new settings, and the former ones did not come back completely. Check /etc/nfs.conf.d/zino.conf and its journal: journalctl -u nfs-server"
        }
        (Reason::CommandFailed, Nfs) => {
            "The NFS server did not restart. Until it runs again, clients wait. Check its journal: journalctl -u nfs-server"
        }
        (Reason::Unverified, Nfs) => {
            "The restart ended, but the NFS server does not run. Check its journal: journalctl -u nfs-server"
        }
        (Reason::CommandFailed, Accounts) => {
            "Samba did not take the change. Check the account before trying again."
        }
        (Reason::CommandFailed, People) => {
            "The host did not take the change. Check its accounts and groups before trying again."
        }
        (Reason::Exists, People) => "This name is in use already. Nothing ran.",
        (Reason::Unverified, People) => {
            "The helper ran the command, but the result could not be read back. Check the accounts and groups before trying again."
        }
        (Reason::NoPerson, People) => {
            "Only accounts of people can join or leave a group here. Nothing ran."
        }
        (Reason::Unsupported, Accounts) => {
            "Samba does not keep these passwords on this host, so Zino cannot change them."
        }
        (Reason::Stale, _) => {
            "The dataset changed after the preview. Nothing ran. Review it again."
        }
        (Reason::NotGranted, Shares) => {
            "The helper was started with --datasets for another dataset. Nothing ran."
        }
        (Reason::CommandFailed, Shares) => {
            "The filesystem did not take the change, and no share changed. Check its properties and permissions before trying again."
        }
        (Reason::UnsafeFile, Shares) => {
            "The filesystem could not be opened at its mountpoint. Its path must not use symlinks. Nothing ran."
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
        (Reason::CommandFailed, Mountpoint) => {
            "zfs reported a failure. Check where the filesystem and its children are mounted before trying again."
        }
        (Reason::InUse, Mountpoint) => {
            "OpenZFS could not unmount the filesystem or one that moves with it, usually because a program still uses it. Nothing moved."
        }
        (Reason::CommandFailed, Key) => {
            "OpenZFS reported a failure. A program or the NFS server may still use the filesystem. “Restart NFS server” on the Shares page releases it. Check the key and mount state before trying again."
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
        (Reason::SourceMissing, _) => {
            "The snapshot has no file at this path. Check its spelling. Files of a child dataset are in the snapshots of that dataset."
        }
        (Reason::DirectoryMissing, _) => {
            "The directory of this file no longer exists in the dataset. Create it again, or clone the snapshot to reach the file."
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
        (Reason::GrantMissing, _) => {
            "The helper may change this dataset, but it is missing. The helper takes it up once it is there. Nothing ran."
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
            "Only part of the key operation completed. Check whether the key is loaded and what is mounted. While the key is loaded, `zfs mount NAME` as root mounts a filesystem."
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
        (Reason::RestoreNotGranted, _) => {
            "The helper does not restore files. HELPER_OPTIONS in /etc/default/zino needs `--restore` after the datasets. Run `systemctl restart zino-helper` as root afterwards. Nothing ran."
        }
        (Reason::JobRunning, _) => {
            "Work on files is still running. Wait for it or stop it first. Nothing ran."
        }
        (Reason::Swapping, _) => "The swap has started and can no longer be stopped.",
        (Reason::EarlierHelper, _) => {
            "An earlier helper started this work, so this one cannot stop it. It ends on its own."
        }
        (Reason::InUse, _) => {
            "A program has a file open for writing. Stop it and try again. Nothing changed."
        }
        (Reason::CopyFailed, _) => {
            "The copy could not be completed or verified. Check the unfinished copy before trying again."
        }
        (Reason::CopyDiffers, _) => {
            "The copy differs from the original. Check both datasets before trying again."
        }
        (Reason::PartlySwapped, _) => {
            "The swap stopped halfway. The original still exists. Check the names ending in -old and -new and what is mounted."
        }
        (Reason::NotRestored, _) => {
            "Cleanup could not be verified. Check the original and the copy, their mountpoints and read-only state."
        }
        (Reason::NotShared, Key) => {
            "Everything is unlocked and mounted, but OpenZFS could not share it all. `zfs share NAME` as root shares a filesystem."
        }
        (Reason::NotShared, _) => {
            "The dataset is in its place, but OpenZFS could not share it again. Run zfs share for it."
        }
        (Reason::PartlyChanged, _) => "Some files keep their former permissions.",
        (Reason::SharesNotGranted, _) => {
            "The running helper was started without --shares. Nothing ran."
        }
        (Reason::SmbUsersNotGranted, _) => {
            "The running helper was started without --smb-users. Nothing ran."
        }
        (Reason::PeopleNotGranted, _) => {
            "The running helper was started without --accounts. Nothing ran."
        }
        (Reason::ParametersNotGranted, _) => {
            "The running helper was started without --module-parameters. Nothing ran."
        }
        (Reason::ForeignFile, Schedules) => {
            "Zino's file for this timer was changed by hand, so Zino leaves it alone. Move its lines to another file beside it first, or choose a time that needs no file. Nothing ran."
        }
        (Reason::CalendarRefused, _) => {
            "systemd on this host does not take this time, or it never comes. Nothing ran."
        }
        (Reason::ForeignFile, _) => {
            "/etc/modprobe.d/zino.conf was changed by hand, so Zino leaves it alone. Move its lines to another file there first. Nothing ran."
        }
        (Reason::UnsafeConfiguration, _) => {
            "/etc/modprobe.d is missing, or others than root can change it. Nothing ran."
        }
        (Reason::BootsFromZfs, _) => {
            "This host starts from ZFS, so a change also needs a new boot image, which Zino cannot build yet. Nothing ran."
        }
        (Reason::ParametersRefused, _) => {
            "ZFS did not take the change. The former values are back, and nothing is saved."
        }
        (Reason::ParametersNotRestored, _) => {
            "ZFS did not take the change, and the former values did not come back completely. Compare the running and saved values on the page Host before you restart the host."
        }
        (Reason::SchedulesNotGranted, _) => {
            "The running helper was started without --schedules. Nothing ran."
        }
        (Reason::UpgradeNotGranted, _) => {
            "The running helper was started without --pool-upgrade for this pool. Nothing ran."
        }
        (Reason::PoolReplaced, _) => {
            "Another pool has the name that --pool-upgrade gave the helper. Restart the helper if it may upgrade this one. Nothing ran."
        }
        (Reason::PoolSuspended, _) => {
            "The pool is suspended, and ZFS changes nothing on it in this state. Nothing ran."
        }
        (Reason::TimerMasked, _) => {
            "Someone has masked this timer, so systemd does not start it. Nothing ran. `systemctl unmask` as root allows it again."
        }
        (Reason::TimerMissing, _) => {
            "OpenZFS did not install this timer, or systemd cannot read it. Nothing ran."
        }
        (Reason::SettingsUnreachable, _) => {
            "Zino cannot read or write ~/.config/zino/config.toml with your rights. Nothing was saved."
        }
        (Reason::SettingsNotKept, _) => {
            "You have no Linux account here, and this Zino runs without a state directory, so it cannot save your settings. The defaults of the host count."
        }
        (Reason::SettingsFull, _) => {
            "Zino keeps the settings of 1000 people without a Linux account, and all places are taken. It cannot save yours. The defaults of the host count."
        }
        (Reason::SettingsUnclear, _) => {
            "Zino cannot change ~/.config/zino/config.toml without losing something in it. Nothing was saved. Correct the file by hand first."
        }
        (Reason::ScheduleRefused, _) => "A step did not work. The schedule is as it was.",
        (Reason::ScheduleUnfinished, _) => {
            "Only a part of the change is done. The former schedule may still run beside the new one. Choose the same again to finish the rest."
        }
        (Reason::SystemGroup, _) => {
            "Zino leaves groups of the system alone, and names that can stand for root. Nothing ran."
        }
        (Reason::NoPerson, _) => {
            "Only accounts of people can sign in over SMB, not root or those of the system. Nothing ran."
        }
        (Reason::PasswordSync, _) => {
            "Samba is set to change the Linux password together with the SMB password. Whoever knows the SMB password of an account that can become root could then become root too.\nPut `unix password sync = no` into [global] of /etc/samba/smb.conf, in place of an existing line, and run `smbcontrol smbd reload-config` as root. Nothing ran."
        }
        (Reason::PasswordRefused, _) => {
            "The password is shorter than Samba allows or longer than 254 bytes. Nothing ran."
        }
        (Reason::ExportRefused, _) => {
            "The NFS server did not take every export. The former exports are back. Enter a host by its address or full name, not by an alias."
        }
        (Reason::SharesRefused, _) => {
            "Samba cannot use the new shares. The former ones are still in place."
        }
        (Reason::SharesNotRestored, _) => {
            "The server did not take the change, and the former shares did not come back completely. Check /etc/exports.d/zino.exports and /etc/samba/zino.conf."
        }
        (Reason::Shared, _) => "Zino shares this filesystem. Remove its share first. Nothing ran.",
        (Reason::MountpointInUse, _) => {
            "The new mountpoint is not an empty directory, is a mount already or belongs to another dataset. Nothing ran."
        }
        (Reason::UnsafeMountpoint, _) => {
            "Every directory above the new mountpoint must belong to root, be writable only by root and be no symlink. Nothing ran."
        }
        (Reason::SignInRefused, _) => "Sign-in failed.",
        (Reason::WrongPeer, _) => "The helper serves a different account.",
        (
            Reason::BadRequest
            | Reason::UnsupportedVersion
            | Reason::UnknownOperation
            | Reason::InvalidPool,
            _,
        ) => {
            "The helper did not accept the request. Restart Zino and its helper, which must come from the same version."
        }
    }
}

/// Why a text gives no dates.
pub(crate) fn calendar(refused: calendar::Refused) -> String {
    use calendar::Refused;
    let text = match refused {
        Refused::Empty => "Enter a time, for example `Sat 03:00`.",
        Refused::TooLong => "This time is too long.",
        Refused::Character => {
            "A time has only letters, digits, spaces and * - , . : / ~ _ +, for example `Sat 03:00`."
        }
        Refused::Cron => {
            "This looks like a line for cron. systemd writes it as days, date and time, for example `Sat 03:00` or `*-*-01 02:30`."
        }
        Refused::Unknown => {
            "systemd does not understand this time. Examples are `Sat 03:00` and `*-*-01 02:30`."
        }
        Refused::Never => "This time never comes.",
        Refused::Read(error) => {
            return format!("systemd could not check the time: {}.", describe(error));
        }
    };
    text.into()
}

/// How the helper of this server is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Start {
    /// By the operator, with `sudo` in a terminal.
    Terminal,
    /// By systemd, with its options in a file (ADR 0049).
    Service,
}

/// The helper command that grants an operation of `kind` on `target`.
pub fn helper_command(kind: Kind, target: &str) -> String {
    match kind {
        Kind::Maintenance => "sudo zino helper".into(),
        Kind::Nfs => helper_command(Kind::Shares, ""),
        Kind::Shares if target.is_empty() => "sudo zino helper --datasets DATASET --shares".into(),
        Kind::Shares => format!("sudo zino helper --datasets {} --shares", quote(target)),
        // They belong to the host, not to a dataset.
        Kind::Accounts => "sudo zino helper --datasets DATASET --shares --smb-users".into(),
        Kind::People => "sudo zino helper --datasets DATASET --shares --accounts".into(),
        Kind::Parameters => "sudo zino helper --module-parameters".into(),
        Kind::Schedules => "sudo zino helper --schedules".into(),
        Kind::Upgrade => format!("sudo zino helper --pool-upgrade {}", quote(target)),
        _ => format!("sudo zino helper --datasets {}", quote(target)),
    }
}

/// What a running job does, for a page that does not follow its steps.
pub(crate) fn at_work(action: &FileAction) -> &'static str {
    match action {
        FileAction::Rewrite => "Existing files are being rewritten.",
        FileAction::Recordsize(_) => "Existing files are being copied to a new record size.",
        FileAction::Permissions(_) => "Existing files are getting new permissions.",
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
            JobStep::ChangingPermissions => {
                format!("Changing permissions, {} changed", job.changed)
            }
            JobStep::Copying => format!("Copying files to {copy}"),
            JobStep::Comparing => format!("Comparing {copy} with the original"),
            JobStep::Waiting => format!("Waiting until no program uses {name}"),
            JobStep::Swapping => "Swapping the names".into(),
        };
        return (Outcome::Running, step);
    };
    if let FileAction::Permissions(_) = job.work.action {
        return changed_permissions(job, result);
    }
    match result {
        JobResult::Done if copying => (
            Outcome::Completed,
            format!("The original is kept as {original}. Destroy it once everything works."),
        ),
        JobResult::Done => (Outcome::Completed, String::new()),
        JobResult::Stopped if copying => (
            Outcome::Cancelled,
            format!("{name} is unchanged. Check {copy} before trying again."),
        ),
        JobResult::Stopped => (
            Outcome::Cancelled,
            "Files that were already rewritten stay that way.".into(),
        ),
        JobResult::Failed(Reason::Stale) if copying => (
            Outcome::Failed,
            format!(
                "{name} or {copy} changed during the work. The names were not swapped. Check both datasets before trying again."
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
                "The helper stopped before the end. No data was removed, but {name} can still be read-only. Run `zfs mount -o remount,rw {}` as root to change that.",
                quote(name)
            ),
        ),
        JobResult::Unknown => (
            Outcome::Unknown,
            "The helper stopped before the end. The files are intact.".into(),
        ),
    }
}

fn changed_permissions(job: &Job, result: JobResult) -> (Outcome, String) {
    let changed = format!("Files and directories changed: {}.", job.changed);
    match result {
        JobResult::Done => (Outcome::Completed, changed),
        JobResult::Stopped => (
            Outcome::Cancelled,
            format!("{changed} The others keep their permissions."),
        ),
        JobResult::Failed(Reason::PartlyChanged) => (
            Outcome::Failed,
            format!("{changed} Failed: {}.", job.failed),
        ),
        JobResult::Failed(Reason::Unverified) => (
            Outcome::Failed,
            format!("{changed} The top directory changed meanwhile. Apply its permissions again."),
        ),
        JobResult::Failed(why) => (Outcome::Failed, reason(why, Kind::Files).into()),
        JobResult::Unknown => (
            Outcome::Unknown,
            "The helper stopped before the end. Some files may keep their former permissions."
                .into(),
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
        ReadError::Pending => "It still runs. Load the page again to see it.",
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
    use zino_core::change::{FileWork, Target};

    use super::*;

    #[test]
    fn the_nfs_server_needs_the_grant_for_shares() {
        let command = "sudo zino helper --datasets DATASET --shares";
        assert_eq!(helper_command(Kind::Nfs, "tank"), command);
    }

    // A host such as Proxmox VE has no sudo.
    #[test]
    fn a_copy_that_stopped_halfway_names_a_command_for_root() {
        let job = Job {
            id: 1,
            work: FileWork {
                dataset: Target {
                    name: "tank/my data".into(),
                    guid: "1".into(),
                },
                action: FileAction::Recordsize("1M".into()),
                copy_from: Some(131072),
                physical: false,
            },
            uid: 1000,
            person: None,
            step: JobStep::Copying,
            changed: 0,
            failed: 0,
            result: Some(JobResult::Unknown),
            native: None,
            ended_at: None,
        };
        let (outcome, text) = super::job(&job);
        assert_eq!(outcome, Outcome::Unknown);
        assert!(
            text.contains("Run `zfs mount -o remount,rw 'tank/my data'` as root"),
            "{text}"
        );
        assert!(!text.contains("sudo"), "{text}");
    }
}
