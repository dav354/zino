//! Why the helper refuses or fails; shared by its answers and by the plans it checks.

use serde::{Deserialize, Serialize};

/// Fixed refusal reasons; never raw command output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    WrongPeer,
    /// Whatever is wrong with the name, the password or the account.
    SignInRefused,
    BadRequest,
    UnsupportedVersion,
    UnknownOperation,
    ReadOnly,
    InvalidPool,
    UnknownPool,
    IdentityChanged,
    Stale,
    NotAllowed,
    StatusFailed,
    OutputLimit,
    UnsafeFile,
    /// The snapshot has no file at this path.
    SourceMissing,
    /// The directory of the file is gone from the live filesystem.
    DirectoryMissing,
    FileTooLarge,
    NoSpace,
    DestinationExists,
    RestoreTimeout,
    RestoreFailed,
    CommandFailed,
    UnsafeKeyFile,
    KeyUnchanged,
    KeyPartlyApplied,
    /// The granted root was renamed, replaced or removed.
    ScopeChanged,
    /// No dataset had the granted name since the helper started.
    GrantMissing,
    /// This helper has no grant, another grant, or the target is outside it.
    NotGranted,
    /// A dataset or snapshot with this name already exists.
    Exists,
    /// The command succeeded but the result could not be read back.
    Unverified,
    /// The pool, dataset type, a feature or a source does not support this value.
    Unsupported,
    /// Another write is still running; this one did not start (ADR 0030).
    Busy,
    /// The write lock could not be opened.
    LockFailed,
    /// A native reading did not finish within its limit.
    TimedOut,
    /// The requesting account could not create a file in the restore's target directory.
    TargetNotWritable,
    /// The helper of the service runs without `--restore`.
    RestoreNotGranted,
    /// Work on files is still running; only one such job runs at a time.
    JobRunning,
    /// The job belongs to a helper that is gone.
    EarlierHelper,
    /// The swap must finish once it has started.
    Swapping,
    /// A program has a file of the dataset open for writing.
    InUse,
    CopyFailed,
    /// The finished copy is not the same as the original.
    CopyDiffers,
    /// The swap of the names stopped halfway.
    PartlySwapped,
    /// The original or the unfinished copy could not be put back safely.
    NotRestored,
    /// OpenZFS could not share the dataset again.
    NotShared,
    /// Some files kept their former permissions.
    PartlyChanged,
    /// The helper runs without `--shares`.
    SharesNotGranted,
    /// The helper runs without `--smb-users`.
    SmbUsersNotGranted,
    /// The helper runs without `--accounts`.
    PeopleNotGranted,
    /// Root, a part of the system or no account at all.
    NoPerson,
    /// A group of the system, or a name that some software trusts like root.
    SystemGroup,
    /// Samba would let whoever knows this SMB password also set the Linux password of an account
    /// that can become root.
    PasswordSync,
    /// Too short for Samba's own policy, or too long for `smbpasswd`.
    PasswordRefused,
    /// The NFS server did not take every export; the former file is back.
    ExportRefused,
    /// Samba cannot use the new shares; the former file is back.
    SharesRefused,
    /// The NFS server does not run with the new settings; the former file is back.
    SettingsRefused,
    /// The same as one of these three, but the former state did not come back completely.
    SharesNotRestored,
    /// The helper runs without `--module-parameters`.
    ParametersNotGranted,
    /// Zino's own file was changed by hand or is not a plain file of root.
    ForeignFile,
    /// Others can change the directory of Zino's own file, or it is missing.
    UnsafeConfiguration,
    /// `/` is on ZFS, so the change would also need a new boot image.
    BootsFromZfs,
    /// The module or `modprobe` does not take a value; everything is as before.
    ParametersRefused,
    /// The same, but the former state did not come back completely.
    ParametersNotRestored,
    /// The helper runs without `--schedules`.
    SchedulesNotGranted,
    /// The helper runs without `--pool-upgrade` for this pool.
    UpgradeNotGranted,
    /// Another pool has the name of the one that the helper may upgrade.
    PoolReplaced,
    /// The pool waits for its devices, and ZFS refuses to change it.
    PoolSuspended,
    /// Someone has masked the timer.
    TimerMasked,
    /// The timer of OpenZFS is missing or cannot be read.
    TimerMissing,
    /// systemd cannot read the time, or it never comes.
    CalendarRefused,
    /// A step did not work, and everything is as before.
    ScheduleRefused,
    /// A later step did not work, so the former schedule may still run beside the new one.
    ScheduleUnfinished,
    /// The home of the person cannot be read or written.
    SettingsUnreachable,
    /// The person has no Linux account, and this run has no place of its own for their settings.
    SettingsNotKept,
    /// As many people without a Linux account have settings as Zino keeps.
    SettingsFull,
    /// The file with the settings is no TOML or has another structure, so it stays as it is.
    SettingsUnclear,
    /// Zino exports the filesystem.
    Shared,
    /// The new mountpoint has contents, is one already or belongs to another dataset.
    MountpointInUse,
    /// A symlink leads to the new mountpoint, or someone other than root could replace it.
    UnsafeMountpoint,
}

impl Reason {
    /// Its name in the protocol, the log and the page.
    pub fn code(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }
}
