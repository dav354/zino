//! The SMB shares and NFS exports of the host, from every source that can define them.

mod accounts;
mod nfs;
mod nfsd;
#[cfg(test)]
mod nfsd_tests;
pub(crate) mod plan;
mod samba;
#[cfg(test)]
mod samba_tests;
mod smb;
mod takeover;
mod versions;

pub use accounts::{
    AccountAction, AccountPlan, AccountRefused, SmbAccounts, entries, minimum, own_database,
    password_fits, password_sync,
};
pub use nfsd::{
    Configured, MAX_CLIENTS, MAX_THREADS, NFS_CONF, NFS_CONF_DIR, NFSD_DIR, NfsClient, NfsServer,
    NfsSettings, NfsSettingsPlan, NfsVersion, OWN_NFS_CONF, own_settings,
};
pub(crate) use plan::shareable;
pub use plan::{
    Changes, Export, ExportPlan, NfsRestart, Offer, Reading, Refused, exported, own_exports,
    write_exports,
};
pub use samba::{
    Connection, SmbChanges, SmbPlan, SmbShare, connections, effective, global_modules,
    includes_own, own_shares, takes_guests, with_own, without_mac, write_shares,
};
pub use smb::key;
pub use takeover::{Lost, Removal, Takeover, foreign_export, foreign_smb};
pub use versions::Versions;

use std::collections::BTreeMap;

use futures_util::future::join3;
use serde::{Deserialize, Serialize};

use crate::dataset::{Dataset, DatasetKind, Sharing, sharing};
use crate::query::{Query, Runner};
use crate::zpool::ReadError;

pub const EXPORTS: &str = "/etc/exports";
pub const EXPORTS_DIR: &str = "/etc/exports.d";
pub const ACTIVE_EXPORTS: &str = "/var/lib/nfs/etab";
/// The only files in which Zino defines shares (ADR 0005).
pub const OWN_EXPORTS: &str = "/etc/exports.d/zino.exports";
pub const SAMBA: &str = "/etc/samba/smb.conf";
pub const OWN_SHARES: &str = "/etc/samba/zino.conf";
/// Exists while Samba runs.
pub const SMBD_PID: &str = "/run/samba/smbd.pid";
/// Exists while `avahi-daemon` runs, which tells the network about Time Machine targets.
pub const AVAHI_PID: &str = "/run/avahi-daemon/pid";
/// The statistics of the NFS server.
pub const NFSD: &str = "/proc/net/rpc/nfsd";
/// Written by OpenZFS from `sharenfs`.
const ZFS_EXPORTS: &str = "/etc/exports.d/zfs.exports";

/// Which servers the host has. Without one, nothing about it is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Servers {
    pub smb: bool,
    pub nfs: bool,
}

impl Servers {
    pub fn any(self) -> bool {
        self.smb || self.nfs
    }
}

/// Whether the statistics of the NFS server count any threads.
pub fn nfsd_runs(statistics: &str) -> bool {
    let threads = statistics.lines().find_map(|line| line.strip_prefix("th "));
    threads.is_some_and(|threads| !threads.starts_with("0 "))
}

/// The files that define shares, as text.
#[derive(Debug, Clone)]
pub struct Files {
    /// `/etc/exports` and the files beside it by path, in the order in which `exportfs` reads them.
    pub exports: Result<Vec<(String, String)>, ReadError>,
    /// What the NFS server offers now.
    pub active: Result<String, ReadError>,
    /// Zino's own Samba file; empty if there is none.
    pub own_shares: Result<String, ReadError>,
    pub smbd_runs: bool,
    pub avahi_runs: bool,
    /// The table of exports can be full while the server is stopped.
    pub nfsd_runs: bool,
    /// `/etc/nfs.conf` and the files beside it, in the order in which their values count.
    pub nfs_conf: Result<Vec<(String, String)>, ReadError>,
}

impl Default for Files {
    fn default() -> Self {
        let none = ReadError::Unavailable;
        Self {
            exports: Err(none),
            active: Err(none),
            own_shares: Err(none),
            smbd_runs: false,
            avahi_runs: false,
            nfsd_runs: false,
            nfs_conf: Err(none),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Protocol {
    Smb,
    Nfs,
}

/// Who defined a share, and so who may change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Managed,
    /// `sharenfs` or `sharesmb`.
    OpenZfs,
    External,
    /// Zino's file and another one define the same share.
    Conflict,
    /// In Zino's file, which holds something that Zino does not write.
    Edited,
}

/// Whether the server offers what is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Active,
    /// Saved, but not or not like this in use.
    Inactive,
    /// In use, but no file brings it back after a restart.
    Unsaved,
    /// Only root could tell.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    /// An account, a group, a client or a network.
    pub who: String,
    pub write: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    pub protocol: Protocol,
    /// The name of an SMB share, the path of an export.
    pub name: String,
    pub path: String,
    pub access: Vec<Access>,
    pub origin: Origin,
    /// The file that defines it, if known.
    pub file: Option<String>,
    pub state: State,
    /// Whether it refuses access while its filesystem is not mounted.
    pub guarded: bool,
    /// The filesystem that holds the path, and whether it is mounted.
    pub dataset: Option<(String, bool)>,
    /// Whether the path is where that filesystem belongs, not a directory in it.
    pub whole: bool,
}

/// Every share that could be read, and what could not.
#[derive(Debug, Default)]
pub struct Shares {
    pub shares: Vec<Share>,
    pub nfsd_runs: bool,
    pub errors: Vec<(&'static str, ReadError)>,
}

/// Read every source of the installed servers. One that fails does not hide the others.
pub async fn observe(
    runner: &impl Runner,
    installed: Servers,
    datasets: Option<&BTreeMap<String, Dataset>>,
) -> Shares {
    let (files, samba, native) = join3(
        runner.share_files(),
        async {
            match installed.smb {
                true => Some(runner.run(Query::Samba).await),
                false => None,
            }
        },
        runner.run(Query::Sharing),
    )
    .await;
    let mut found = Shares::default();
    let native = match sharing(native.capture()) {
        Ok(native) => native,
        Err(error) => {
            found.errors.push(("the OpenZFS sharing properties", error));
            BTreeMap::new()
        }
    };
    if let Some(samba) = samba {
        match (samba.capture().complete(), files.own_shares) {
            (Ok((text, _)), Ok(own)) => {
                let text = String::from_utf8_lossy(text);
                found
                    .shares
                    .extend(smb::shares(&text, &own, files.smbd_runs));
            }
            (Err(error), _) | (_, Err(error)) => {
                found.errors.push(("the Samba configuration", error));
            }
        }
        found.shares.extend(smb::native(&native));
    }
    if installed.nfs {
        found.nfsd_runs = files.nfsd_runs;
        match (files.exports, files.active) {
            (Ok(saved), Ok(active)) => {
                let active = if files.nfsd_runs { active.as_str() } else { "" };
                found.shares.extend(nfs::shares(&saved, active));
            }
            (Err(error), _) | (_, Err(error)) => found.errors.push(("the NFS exports", error)),
        }
        add_unshared(&mut found.shares, &native, datasets);
    }
    for share in &mut found.shares {
        // `sharesmb` belongs to a dataset, not to a path.
        if let Some(datasets) = datasets {
            match &share.dataset {
                Some((name, _)) => {
                    let place = datasets.get(name).and_then(place);
                    share.path = place.map_or("", |(path, _)| path).into();
                    share.dataset = Some((name.clone(), place.is_some_and(|(_, on)| on)));
                }
                None => share.dataset = holder(datasets, &native, &share.path),
            }
            let holder = share.dataset.as_ref();
            let place = holder.and_then(|(name, _)| place(datasets.get(name)?));
            share.whole = place.is_some_and(|(path, _)| path == share.path);
        }
    }
    found
        .shares
        .sort_by(|a, b| (&a.path, a.protocol, &a.name).cmp(&(&b.path, b.protocol, &b.name)));
    found
}

/// Filesystems with `sharenfs` that OpenZFS does not share now, for example since unlocking.
fn add_unshared(
    shares: &mut Vec<Share>,
    native: &BTreeMap<String, Sharing>,
    datasets: Option<&BTreeMap<String, Dataset>>,
) {
    let shared = native
        .iter()
        .filter(|(_, sharing)| sharing.nfs != "off" && sharing.mountable);
    for (name, _) in shared {
        let Some((path, _)) = datasets.and_then(|d| d.get(name)).and_then(place) else {
            continue;
        };
        let listed = shares.iter().any(|share| {
            share.protocol == Protocol::Nfs && share.origin == Origin::OpenZfs && share.path == path
        });
        if !listed {
            shares.push(Share {
                protocol: Protocol::Nfs,
                name: path.into(),
                path: path.into(),
                access: Vec::new(),
                origin: Origin::OpenZfs,
                file: None,
                state: State::Inactive,
                guarded: true,
                dataset: None,
                whole: true,
            });
        }
    }
}

/// Where a filesystem is or would be mounted, or a word such as `none`.
fn place(dataset: &Dataset) -> Option<(&str, bool)> {
    match &dataset.kind {
        DatasetKind::Filesystem {
            mounted,
            mountpoint,
        } => Some((&mountpoint.value, *mounted)),
        _ => None,
    }
}

/// The filesystem closest above `path`. Of several for the same place the mounted one counts.
fn holder(
    datasets: &BTreeMap<String, Dataset>,
    native: &BTreeMap<String, Sharing>,
    path: &str,
) -> Option<(String, bool)> {
    // One with `canmount=off` only passes its mountpoint on to its children.
    let holds = |name: &String| native.get(name).is_none_or(|sharing| sharing.mountable);
    datasets
        .iter()
        .filter_map(|(name, dataset)| Some((name, place(dataset)?)))
        .filter(|(_, (at, _))| {
            path.strip_prefix(at.trim_end_matches('/'))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
        .filter(|(name, _)| holds(name))
        .max_by_key(|(_, (at, mounted))| (at.len(), *mounted))
        .map(|(name, (_, mounted))| (name.clone(), mounted))
}

/// Words separated by white space; double quotes keep them together. Like `exportfs` and Samba,
/// this leaves a no-break space in its word.
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = None::<String>;
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            c if c.is_ascii_whitespace() && !quoted => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

#[cfg(test)]
mod tests;
