//! The fixed, read-only queries of the host and their answers.
//!
//! Callers choose a [`Query`], never an argument vector. Targeted queries use
//! inventory names after `--`. Who runs them is up to the [`Runner`].

use std::future::Future;

use futures_util::future::join;

use crate::acl::Permissions;
use crate::calendar::Calendar;
use crate::parameter::ModuleFiles;
use crate::schedule::timer::Own;
use crate::schedule::{self, selftest, snapshots};
use crate::share::{Files, Servers};
use crate::task::{self, Entry};
use crate::upgrade;
use crate::zpool::{Capture, PoolSummary, ReadError, parse_pools};

pub const ZPOOL: &str = "/usr/sbin/zpool";
pub const ZFS: &str = "/usr/sbin/zfs";
pub const RSYNC: &str = "/usr/bin/rsync";
/// The servers of file shares. Whether they are there decides what Zino shows.
pub const SMBD: &str = "/usr/sbin/smbd";
const GETENT: &str = "/usr/bin/getent";
pub const EXPORTFS: &str = "/usr/sbin/exportfs";
const NFSCONF: &str = "/usr/sbin/nfsconf";
pub const SMBCONTROL: &str = "/usr/bin/smbcontrol";
const SMBSTATUS: &str = "/usr/bin/smbstatus";
pub const SMBPASSWD: &str = "/usr/bin/smbpasswd";
pub const USERADD: &str = "/usr/sbin/useradd";
pub const GROUPADD: &str = "/usr/sbin/groupadd";
pub const GPASSWD: &str = "/usr/bin/gpasswd";
const PDBEDIT: &str = "/usr/bin/pdbedit";
pub const TESTPARM: &str = "/usr/bin/testparm";
/// Its own configuration is [`crate::schedule::SANOID`].
pub const SANOID: &str = "/usr/sbin/sanoid";
pub const SYSTEMCTL: &str = "/usr/bin/systemctl";
const SYSTEMD_ANALYZE: &str = "/usr/bin/systemd-analyze";
const JOURNALCTL: &str = "/usr/bin/journalctl";
pub const JOURNAL_FIELDS: &str = "--output-fields=MESSAGE,UNIT,MESSAGE_ID,_UID,_PID";
const MODINFO: &str = "/usr/sbin/modinfo";
const MODPROBE: &str = "/usr/sbin/modprobe";
const DATASET_COLUMNS: &str = "name,guid,type,used,available,referenced,mounted,mountpoint,volsize";
const DATASET_PROPERTIES: &str = "guid,compression,quota,encryption,keystatus";
const DEPENDENCIES: &str = "guid,origin,clones,userrefs,usedbysnapshots,usedbydataset,usedbychildren,usedbyrefreservation,encryptionroot";
const SETTABLE: &str = "guid,compression,atime,recordsize,sync,quota,reservation";
const UNIT_PROPERTIES: &str = "--property=Id,LoadState,ActiveState,UnitFileState,Unit,TimersCalendar,TimersMonotonic,Result,ExecMainStartTimestamp,ConditionResult,ConditionTimestamp";
const DEFAULT_QUOTAS: &str = "guid,defaultuserquota,defaultgroupquota";

/// The complete set of host queries the explorer may run.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Query {
    Version,
    PoolList,
    PoolStatus,
    PoolFeatures,
    DatasetList,
    /// The columns of `DatasetList` for one filesystem or volume.
    Dataset(String),
    DatasetProperties,
    /// Key roots, members and mount policy for one pool.
    Keys(String),
    VolumeBlockSize(String),
    /// A clone's origin, bound to its GUID.
    Origin(String),
    /// The properties of every dataset that a reviewed change may set, with their sources.
    Settable,
    /// Those of one dataset, which stays fast on a host with thousands of them.
    SettableOf(String),
    /// Of one dataset. Fails before OpenZFS 2.4.
    DefaultQuotas(String),
    /// Every property of one dataset.
    AllProperties(String),
    /// What was written to a dataset since one of its snapshots, see [`Query::written`].
    Written {
        dataset: String,
        properties: String,
    },
    /// Whether `rsync` is installed.
    Rsync,
    /// `sharenfs` and `sharesmb` of every filesystem.
    Sharing,
    /// One setting of the NFS server as it reads its files. Fails if none of them has it.
    NfsSetting(&'static str),
    /// Whether this filesystem and those below it apply ACLs.
    AclTypes(String),
    /// Samba's configuration as it reads it, with every included file.
    Samba,
    /// Who uses which Samba share. Only root can tell.
    Connections,
    /// The accounts in Samba's own password database, without their hashes. For root only.
    SmbAccounts,
    /// The shortest password that Samba lets people choose.
    SmbMinimum,
    /// Every account and every group, also those of a directory service.
    Users,
    Groups,
    /// Origin, encryption root and snapshot space of a dataset; clones and holds of its snapshots.
    Dependencies(String),
    /// Snapshots of exactly this dataset, with the bytes that only each of them holds.
    Snapshots(String),
    /// Snapshots of this dataset and every descendant.
    SnapshotTree(String),
    /// Snapshot identities, ordering, holds, clones and deferred deletion.
    SnapshotState {
        anchor: String,
        recursive: bool,
    },
    Bookmarks(String),
    /// A native comparison of validated snapshot names in the granted filesystem.
    Diff {
        from: String,
        to: Option<String>,
    },
    /// The fixed dry run of a typed destroy intent; never a write.
    DestroyPreview {
        target: String,
        recursive: bool,
    },
    /// What the parameters of the ZFS module mean.
    ParameterMeanings,
    /// The options that `modprobe` would load the ZFS module with. It loads nothing.
    ParameterOptions,
    /// Scan and TRIM progress with exact byte counts (ADR 0016).
    TaskStatus,
    /// Every timer, with the services that maintain pools.
    ScheduleUnits,
    /// Four timers of a pool and `cron.service`, by name, so that a missing one shows too.
    PoolTimers([String; 4]),
    /// These timers, and every loaded unit for the self-tests of disks.
    SelfTestUnits(Vec<String>),
    /// The service and timer that take and delete snapshots by the policies of Zino.
    SnapshotUnits,
    /// The last and next run of every timer. `systemctl show` prints these only as text.
    ScheduleTimes,
    /// The properties that control the cron jobs of Debian and `zfs-auto-snapshot`.
    ScheduleProperties,
    /// What systemd makes of a calendar expression, with its next dates.
    Calendar(Calendar),
    /// The same with more dates, to compare two expressions.
    CalendarAhead(Calendar),
    /// The first date after a moment, such as `--base-time=@1802011`.
    CalendarSince {
        calendar: Calendar,
        since: String,
    },
    /// Active scrub and TRIM units, to attribute their work.
    TaskUnits,
    /// ZED's event lines in the system journal.
    ZedHistory,
    /// systemd's messages about the scrub and TRIM units.
    UnitHistory,
    /// For `zino support` only.
    SystemdVersion,
    SambaVersion,
    SupportUnits,
    /// The last lines of Zino in the journal, and those of systemd about it.
    OwnJournal,
}

impl Query {
    /// The space of a dataset and what was written to it since `snapshot`, one of its own.
    pub fn written(dataset: &str, snapshot: &str) -> Self {
        let component = snapshot.split('@').next_back().unwrap_or_default();
        Self::Written {
            dataset: dataset.into(),
            properties: format!("guid,referenced,written@{component}"),
        }
    }

    /// The first date of `calendar` after `since`, in seconds since the epoch.
    pub fn calendar_since(calendar: Calendar, since: u64) -> Self {
        Self::CalendarSince {
            calendar,
            since: format!("--base-time=@{since}"),
        }
    }

    pub fn program(&self) -> &'static str {
        match self {
            Self::PoolList | Self::PoolStatus | Self::PoolFeatures | Self::TaskStatus => ZPOOL,
            Self::Version
            | Self::DatasetList
            | Self::Dataset(_)
            | Self::DatasetProperties
            | Self::Keys(_)
            | Self::VolumeBlockSize(_)
            | Self::Origin(_)
            | Self::Settable
            | Self::SettableOf(_)
            | Self::DefaultQuotas(_)
            | Self::AllProperties(_)
            | Self::Written { .. }
            | Self::Sharing
            | Self::ScheduleProperties
            | Self::AclTypes(_)
            | Self::Dependencies(_)
            | Self::Snapshots(_)
            | Self::SnapshotTree(_)
            | Self::SnapshotState { .. }
            | Self::Bookmarks(_)
            | Self::Diff { .. }
            | Self::DestroyPreview { .. } => ZFS,
            Self::Rsync => RSYNC,
            Self::NfsSetting(_) => NFSCONF,
            Self::Samba => TESTPARM,
            Self::Connections => SMBSTATUS,
            Self::SmbAccounts | Self::SmbMinimum => PDBEDIT,
            Self::Users | Self::Groups => GETENT,
            Self::ParameterMeanings => MODINFO,
            Self::ParameterOptions => MODPROBE,
            Self::SambaVersion => SMBD,
            Self::SystemdVersion
            | Self::SupportUnits
            | Self::TaskUnits
            | Self::ScheduleUnits
            | Self::PoolTimers(_)
            | Self::SelfTestUnits(_)
            | Self::SnapshotUnits
            | Self::ScheduleTimes => SYSTEMCTL,
            Self::Calendar(_) | Self::CalendarAhead(_) | Self::CalendarSince { .. } => {
                SYSTEMD_ANALYZE
            }
            Self::ZedHistory | Self::UnitHistory | Self::OwnJournal => JOURNALCTL,
        }
    }

    pub fn args(&self) -> Vec<&str> {
        let fixed: &[&str] = match self {
            Self::Version => &["version", "-j"],
            Self::PoolList => &["list", "-jp", "-o", "name,guid,health,size,allocated,free"],
            Self::PoolStatus => &["status", "-j"],
            Self::PoolFeatures => &["get", "-j", "all"],
            Self::DatasetList => &[
                "list",
                "-jp",
                "-t",
                "filesystem,volume",
                "-o",
                DATASET_COLUMNS,
            ],
            Self::Dataset(name) => return vec!["list", "-jp", "-o", DATASET_COLUMNS, "--", name],
            Self::DatasetProperties => {
                &["get", "-jp", "-t", "filesystem,volume", DATASET_PROPERTIES]
            }
            Self::Keys(pool) => {
                return vec![
                    "get",
                    "-jp",
                    "-r",
                    "-t",
                    "filesystem,volume",
                    "guid,encryptionroot,keystatus,keyformat,keylocation,mounted,mountpoint,canmount,sharenfs,sharesmb",
                    "--",
                    pool,
                ];
            }
            Self::VolumeBlockSize(name) => {
                return vec!["get", "-jp", "guid,volblocksize", "--", name];
            }
            Self::Origin(name) => return vec!["get", "-jp", "guid,origin", "--", name],
            Self::Settable => &["get", "-jp", "-t", "filesystem,volume", SETTABLE],
            Self::SettableOf(name) => return vec!["get", "-jp", SETTABLE, "--", name],
            Self::DefaultQuotas(name) => return vec!["get", "-jp", DEFAULT_QUOTAS, "--", name],
            Self::AllProperties(name) => return vec!["get", "-jp", "all", "--", name],
            Self::Written {
                dataset,
                properties,
            } => return vec!["get", "-jp", properties, "--", dataset],
            Self::Rsync => &["--version"],
            Self::Sharing => &[
                "get",
                "-jp",
                "-t",
                "filesystem",
                "guid,canmount,sharenfs,sharesmb,setuid,devices",
            ],
            Self::AclTypes(name) => {
                return vec![
                    "get",
                    "-jp",
                    "-r",
                    "-t",
                    "filesystem",
                    "guid,acltype",
                    "--",
                    name,
                ];
            }
            Self::NfsSetting(key) => return vec!["--get", "nfsd", key],
            Self::Samba => &["-s"],
            Self::Connections => &["--json", "--shares"],
            Self::SmbAccounts => &["-L", "-v"],
            Self::SmbMinimum => &["-P", "min password length"],
            Self::Users => &["passwd"],
            Self::Groups => &["group"],
            Self::Dependencies(name) => {
                return vec![
                    "get",
                    "-jp",
                    "-t",
                    "filesystem,volume,snapshot",
                    "-d",
                    "1",
                    DEPENDENCIES,
                    "--",
                    name,
                ];
            }
            Self::Snapshots(name) | Self::SnapshotTree(name) => {
                let (columns, depth): (_, &[_]) = match self {
                    Self::Snapshots(_) => ("name,guid,creation,used", &["-d", "1"]),
                    _ => ("name,guid,creation", &["-r"]),
                };
                let mut args = vec!["list", "-jp", "-t", "snapshot", "-o", columns];
                args.extend(depth);
                args.extend(["--", name]);
                return args;
            }
            Self::SnapshotState { anchor, recursive } => {
                let mut args = vec![
                    "list",
                    "-jp",
                    "-t",
                    "snapshot",
                    "-o",
                    "guid,clones,userrefs,defer_destroy",
                ];
                if *recursive {
                    args.push("-r");
                } else if !anchor.contains('@') {
                    args.extend(["-d", "1"]);
                }
                args.extend(["--", anchor]);
                return args;
            }
            Self::Bookmarks(name) => {
                return vec![
                    "list",
                    "-jp",
                    "-t",
                    "bookmark",
                    "-o",
                    "name,createtxg",
                    "-d",
                    "1",
                    "--",
                    name,
                ];
            }
            Self::Diff { from, to } => {
                let mut args = vec!["diff", "-H", "--", from];
                args.extend(to.as_deref());
                return args;
            }
            Self::DestroyPreview { target, recursive } => {
                let mut args = vec!["destroy", "-nvp"];
                if *recursive {
                    args.push("-r");
                }
                args.extend(["--", target]);
                return args;
            }
            Self::ParameterMeanings => &["-p", "zfs"],
            Self::ParameterOptions => &["-D", "zfs"],
            Self::TaskStatus => &["status", "-jpt"],
            Self::ScheduleUnits => &[
                "show",
                // Otherwise a pattern leaves out what does not run now.
                "--all",
                "--no-pager",
                "--timestamp=unix",
                UNIT_PROPERTIES,
                "--",
                "*.timer",
                "zfs-scrub@*.service",
                "zfs-trim@*.service",
                "zino-selftest-*.service",
                "sanoid.service",
                "zino-snapshots.service",
                "cron.service",
                "smartmontools.service",
            ],
            Self::PoolTimers(names) => {
                let fixed = [
                    "show",
                    "--no-pager",
                    "--property=Id,LoadState,ActiveState,UnitFileState,FragmentPath,DropInPaths,TimersCalendar,TimersMonotonic",
                    "--",
                    "cron.service",
                ];
                return fixed
                    .into_iter()
                    .chain(names.iter().map(String::as_str))
                    .collect();
            }
            Self::SelfTestUnits(timers) => {
                let fixed = [
                    "show",
                    "--all",
                    "--no-pager",
                    "--property=Id,LoadState,ActiveState,FragmentPath,DropInPaths,NeedDaemonReload,TimersCalendar,TimersMonotonic",
                    "--",
                    "zino-selftest-*.timer",
                    "zino-selftest-*.service",
                ];
                return fixed
                    .into_iter()
                    .chain(timers.iter().map(String::as_str))
                    .collect();
            }
            Self::SnapshotUnits => &[
                "show",
                "--no-pager",
                "--property=Id,LoadState,ActiveState,UnitFileState,FragmentPath,NeedDaemonReload",
                "--",
                "zino-snapshots.timer",
                "zino-snapshots.service",
            ],
            Self::ScheduleTimes => &["list-timers", "--all", "--no-pager", "--output=json"],
            Self::ScheduleProperties => &[
                "get",
                "-jp",
                "-t",
                "filesystem,volume",
                "org.debian:periodic-scrub,org.debian:periodic-trim,com.sun:auto-snapshot,\
                 com.sun:auto-snapshot:frequent,com.sun:auto-snapshot:hourly,com.sun:auto-snapshot:daily,\
                 com.sun:auto-snapshot:weekly,com.sun:auto-snapshot:monthly",
            ],
            Self::Calendar(calendar) => {
                return vec!["calendar", "--iterations=3", "--", calendar.as_str()];
            }
            // More than a year of weekly dates.
            Self::CalendarAhead(calendar) => {
                return vec!["calendar", "--iterations=60", "--", calendar.as_str()];
            }
            Self::CalendarSince { calendar, since } => {
                return vec!["calendar", since, "--", calendar.as_str()];
            }
            Self::TaskUnits => &[
                "list-units",
                "--no-pager",
                "--output=json",
                "zfs-scrub@*.service",
                "zfs-trim@*.service",
            ],
            Self::SystemdVersion | Self::SambaVersion => &["--version"],
            Self::SupportUnits => &[
                "show",
                "--no-pager",
                "--property=Id,LoadState,ActiveState,SubState,UnitFileState,Result,ExecMainStatus,NRestarts,DropInPaths",
                "--",
                "zino.socket",
                "zino.service",
                "zino-helper.service",
                "zfs-import-cache.service",
                "zfs-import-scan.service",
                "zfs-mount.service",
                "zfs-zed.service",
                "smbd.service",
                "nfs-server.service",
            ],
            Self::OwnJournal => &[
                "--system",
                "--no-pager",
                "-o",
                "json",
                "-n",
                "200",
                JOURNAL_FIELDS,
                "-u",
                "zino.socket",
                "-u",
                "zino.service",
                "-u",
                "zino-helper.service",
            ],
            Self::ZedHistory => &[
                "--system",
                "--no-pager",
                "-o",
                "json",
                "-n",
                "200",
                JOURNAL_FIELDS,
                "-t",
                "zed",
            ],
            Self::UnitHistory => &[
                "--system",
                "--no-pager",
                "-o",
                "json",
                "-n",
                "200",
                JOURNAL_FIELDS,
                "-u",
                "zfs-scrub@*.service",
                "-u",
                "zfs-trim@*.service",
            ],
        };
        fixed.to_vec()
    }
}

/// Outcome of one command, owned so it can outlive the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    Success { stdout: Vec<u8>, stderr: Vec<u8> },
    Error(ReadError),
}

impl Run {
    pub fn capture(&self) -> Capture<'_> {
        match self {
            Self::Success { stdout, stderr } => Capture::Success { stdout, stderr },
            Self::Error(error) => Capture::Error(*error),
        }
    }
}

/// Executes a [`Query`]. The live implementation runs OpenZFS; tests record calls.
pub trait Runner: Send + Sync + 'static {
    fn run(&self, query: Query) -> impl Future<Output = Run> + Send;
    /// Which file servers the host has.
    fn servers(&self) -> Servers {
        Servers::default()
    }
    /// The largest record size that the module allows, if it says so.
    fn max_recordsize(&self) -> Option<u64> {
        None
    }

    /// The dataset that is mounted at `/`, whatever its `mountpoint` says.
    fn root_dataset(&self) -> Option<String> {
        None
    }
    /// The files that define shares.
    fn share_files(&self) -> impl Future<Output = Files> + Send {
        std::future::ready(Files::default())
    }
    /// The files that schedule maintenance. A missing one is left out.
    fn schedule_files(&self) -> impl Future<Output = schedule::Files> + Send {
        std::future::ready(schedule::Files::new())
    }
    /// What tells which disks have self-tests of Zino, and names for the disks behind `paths`.
    fn self_tests(&self, _paths: Vec<String>) -> impl Future<Output = selftest::Host> + Send {
        std::future::ready(selftest::Host::empty())
    }
    /// Zino's file for sanoid, and the units that run it.
    fn snapshots(&self) -> impl Future<Output = snapshots::Host> + Send {
        std::future::ready(snapshots::Host::empty())
    }
    /// When systemd last had this timer on, from the stamp that it keeps; `None` without one.
    fn timer_used(
        &self,
        _timer: String,
    ) -> impl Future<Output = Result<Option<u64>, ReadError>> + Send {
        std::future::ready(Err(ReadError::Unavailable))
    }
    /// What Zino's own file sets for this timer.
    fn timer_file(&self, _timer: String) -> impl Future<Output = Result<Own, ReadError>> + Send {
        std::future::ready(Ok(Own::None))
    }
    /// The files that hold the parameters of the ZFS module.
    fn module_files(&self) -> impl Future<Output = ModuleFiles> + Send {
        std::future::ready(ModuleFiles::default())
    }
    /// What the host says about the features of pools.
    fn features(&self) -> impl Future<Output = upgrade::Host> + Send {
        std::future::ready(upgrade::Host::default())
    }
    /// Who may use this directory.
    fn permissions(
        &self,
        _path: String,
    ) -> impl Future<Output = Result<Permissions, ReadError>> + Send {
        std::future::ready(Err(ReadError::Unavailable))
    }
}

impl<T: Runner> Runner for std::sync::Arc<T> {
    fn run(&self, query: Query) -> impl Future<Output = Run> + Send {
        (**self).run(query)
    }
    fn servers(&self) -> Servers {
        (**self).servers()
    }
    fn max_recordsize(&self) -> Option<u64> {
        (**self).max_recordsize()
    }

    fn root_dataset(&self) -> Option<String> {
        (**self).root_dataset()
    }
    fn share_files(&self) -> impl Future<Output = Files> + Send {
        (**self).share_files()
    }
    fn schedule_files(&self) -> impl Future<Output = schedule::Files> + Send {
        (**self).schedule_files()
    }
    fn self_tests(&self, paths: Vec<String>) -> impl Future<Output = selftest::Host> + Send {
        (**self).self_tests(paths)
    }
    fn snapshots(&self) -> impl Future<Output = snapshots::Host> + Send {
        (**self).snapshots()
    }
    fn timer_used(
        &self,
        timer: String,
    ) -> impl Future<Output = Result<Option<u64>, ReadError>> + Send {
        (**self).timer_used(timer)
    }
    fn timer_file(&self, timer: String) -> impl Future<Output = Result<Own, ReadError>> + Send {
        (**self).timer_file(timer)
    }
    fn module_files(&self) -> impl Future<Output = ModuleFiles> + Send {
        (**self).module_files()
    }
    fn features(&self) -> impl Future<Output = upgrade::Host> + Send {
        (**self).features()
    }
    fn permissions(
        &self,
        path: String,
    ) -> impl Future<Output = Result<Permissions, ReadError>> + Send {
        (**self).permissions(path)
    }
}

/// Read the same journal sources for the browser and the terminal.
pub async fn read_history(runner: &impl Runner) -> Result<Vec<Entry>, ReadError> {
    let (zed, units) = join(
        runner.run(Query::ZedHistory),
        runner.run(Query::UnitHistory),
    )
    .await;
    task::history(zed.capture(), units.capture())
}

/// Read the pool summary. Status is only needed to confirm a blank listing.
pub async fn observe_pools(runner: &impl Runner) -> Result<Vec<PoolSummary>, ReadError> {
    let list = runner.run(Query::PoolList).await;
    let status = match &list {
        Run::Success { stdout, .. } if stdout.is_empty() => {
            Some(runner.run(Query::PoolStatus).await)
        }
        _ => None,
    };
    parse_pools(list.capture(), status.as_ref().map(Run::capture))
}
