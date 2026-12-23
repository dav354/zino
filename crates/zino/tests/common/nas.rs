//! A NAS in memory: it answers the fixed queries as OpenZFS would and obeys the native commands.
//!
//! Browser and workspace tests put it below the real `serve` and the real
//! helper socket, so only OpenZFS itself is replaced. It never reads the host.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};

use zino_core::change::{
    DEFAULT_QUOTAS, DEFAULT_VOLBLOCKSIZE, PHYSICAL_REWRITE, Passphrase, SETTINGS, Setting,
    in_subtree,
};
use zino_core::dataset::Source;
use zino_core::query::{Query, Run, Runner};
use zino_core::reason::Reason;
use zino_core::zpool::ReadError;
use zino_helper::{self as helper, FileCommand, Grants, Listen, Mounted, Root, Running, Writing};
use zino_system::metrics::{Device, Media, Reader, Source as File};
use zino_web::pam::Account;
use zino_web::session::{IDLE, LIFETIME};
use zino_web::web::{App, Verifier, router};

/// The subtree the tests let the helper change.
pub const GRANT: &str = "demo-media";

const GIB: u64 = 1 << 30;
const TIB: u64 = 1 << 40;
const MIB: u64 = 1 << 20;

/// Midnight before the synthetic scrub; every snapshot time derives from it.
const TODAY: u64 = 1_797_552_000;
const DAY: u64 = 86_400;

pub struct Nas {
    state: Mutex<State>,
    started: Instant,
}

struct State {
    datasets: BTreeMap<String, Entry>,
    /// The next GUID and transaction group.
    next: u64,
    scrubs: BTreeMap<&'static str, Scrub>,
    trouble: Trouble,
    /// Every `zfs` command and every work on files, in order.
    ran: Vec<String>,
}

/// What goes wrong on request.
#[derive(Default)]
pub struct Trouble {
    /// Commands that fail, by their beginning.
    pub commands: Vec<String>,
    /// How often a filesystem is still in use when it should be unmounted.
    pub busy: u32,
    /// How work on files ends.
    pub files: Option<Reason>,
    /// How long each of them takes.
    pub time: Duration,
    /// The pools know the feature for it and have not used it yet.
    pub physical_rewrite: bool,
}

/// The last scrub of a pool. A running one advances with real time.
struct Scrub {
    state: &'static str,
    started: u64,
    ended: u64,
    paused: u64,
    done: u64,
    since: Instant,
}

const SCRUB_RATE: u64 = 256 * MIB;

impl Scrub {
    fn done(&self, total: u64) -> u64 {
        let more = match (self.state, self.paused) {
            ("SCANNING", 0) => self.since.elapsed().as_millis() as u64 * SCRUB_RATE / 1000,
            _ => 0,
        };
        (self.done + more).min(total)
    }
}

/// Name, GUID, health, size and allocated bytes.
const POOLS: [(&str, u64, &str, u64, u64); 2] = [
    ("demo-media", 1001, "ONLINE", 12 * TIB, 5 * TIB),
    ("demo-backup", 1002, "DEGRADED", 8 * TIB, 6 * TIB),
];

/// Pool, mirror with its GUID, and disks with GUID and state.
type Mirror = (
    &'static str,
    &'static str,
    u64,
    [(&'static str, u64, &'static str); 2],
);

const MIRRORS: [Mirror; 3] = [
    (
        "demo-media",
        "mirror-0",
        2001,
        [("sda", 3001, "ONLINE"), ("sdb", 3002, "ONLINE")],
    ),
    (
        "demo-media",
        "mirror-1",
        2002,
        [("sdc", 3003, "ONLINE"), ("sdd", 3004, "ONLINE")],
    ),
    (
        "demo-backup",
        "mirror-0",
        2003,
        [("sde", 3005, "ONLINE"), ("sdf", 3006, "FAULTED")],
    ),
];

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

struct Entry {
    guid: u64,
    /// Space of the live data alone; children and snapshots are added on reading.
    referenced: u64,
    /// The size of a volume; `None` for a filesystem.
    volume: Option<u64>,
    block_size: Option<u64>,
    mountpoint: Option<String>,
    unmounted: bool,
    /// Until it is mounted again.
    read_only: bool,
    /// Set at creation or with `zfs set`, beyond what Zino offers to change.
    other: BTreeMap<String, String>,
    local: BTreeMap<Setting, String>,
    /// Set on an encryption root: whether its key is loaded.
    key: Option<bool>,
    origin: Option<String>,
    snapshots: BTreeMap<String, Snapshot>,
}

struct Snapshot {
    guid: u64,
    txg: u64,
    created: u64,
    used: u64,
    holds: u64,
}

impl State {
    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn add(&mut self, name: impl Into<String>, referenced: u64) -> &mut Entry {
        let entry = Entry {
            guid: self.id(),
            referenced,
            volume: None,
            block_size: None,
            mountpoint: None,
            unmounted: false,
            read_only: false,
            other: BTreeMap::new(),
            local: BTreeMap::new(),
            key: None,
            origin: None,
            snapshots: BTreeMap::new(),
        };
        // The planner refuses occupied names, so nothing is replaced here.
        self.datasets.entry(name.into()).or_insert(entry)
    }

    fn snap(&mut self, dataset: &str, name: &str, created: u64, used: u64) {
        let (guid, txg) = (self.id(), self.id());
        if let Some(entry) = self.datasets.get_mut(dataset) {
            entry.snapshots.insert(
                name.into(),
                Snapshot {
                    guid,
                    txg,
                    created,
                    used,
                    holds: 0,
                },
            );
        }
    }

    /// The dataset itself, then its ancestors up to the pool.
    fn lineage<'a>(&'a self, name: &'a str) -> impl Iterator<Item = (&'a str, &'a Entry)> {
        std::iter::successors(Some(name), |n| n.rsplit_once('/').map(|(parent, _)| parent))
            .filter_map(|n| Some((n, self.datasets.get(n)?)))
    }

    fn value(&self, name: &str, setting: Setting) -> (String, Source) {
        let default = match setting {
            Setting::Compression | Setting::Atime => "on",
            Setting::Recordsize => "131072",
            Setting::Sync => "standard",
            Setting::Quota
            | Setting::Reservation
            | Setting::DefaultUserQuota
            | Setting::DefaultGroupQuota => "0",
        };
        self.lineage(name)
            .take(if setting.inheritable() { usize::MAX } else { 1 })
            .find_map(|(from, entry)| {
                let value = entry.local.get(&setting)?.clone();
                Some((value, inherited(name, from)))
            })
            .unwrap_or((default.into(), Source::Default))
    }

    /// The encryption root and whether its key is loaded.
    fn key<'a>(&'a self, name: &'a str) -> Option<(&'a str, bool)> {
        self.lineage(name)
            .find_map(|(root, entry)| Some((root, entry.key?)))
    }

    fn mountpoint(&self, name: &str) -> (String, Source) {
        self.lineage(name)
            .find_map(|(from, entry)| {
                let point = entry.mountpoint.as_deref()?;
                let path = if point.starts_with('/') {
                    format!("{point}{}", &name[from.len()..])
                } else {
                    point.into()
                };
                Some((path, inherited(name, from)))
            })
            .unwrap_or((format!("/{name}"), Source::Default))
    }

    fn mounted(&self, name: &str) -> bool {
        !self.datasets.get(name).is_some_and(|d| d.unmounted)
            && self.key(name).is_none_or(|(_, loaded)| loaded)
            && self.mountpoint(name).0.starts_with('/')
    }

    fn used(&self, name: &str) -> u64 {
        self.datasets
            .iter()
            .filter(|(n, _)| in_subtree(n, name))
            .map(|(_, e)| e.referenced + e.snapshots.values().map(|s| s.used).sum::<u64>())
            .sum()
    }

    fn available(&self, name: &str) -> u64 {
        let free = if in_subtree(name, "demo-media") { 7 } else { 2 } * TIB;
        self.lineage(name)
            .filter_map(|(n, entry)| {
                let quota: u64 = entry.local.get(&Setting::Quota)?.parse().ok()?;
                (quota > 0).then(|| quota.saturating_sub(self.used(n)))
            })
            .fold(free, u64::min)
    }

    fn clones(&self, snapshot: &str) -> Vec<&str> {
        self.datasets
            .iter()
            .filter(|(_, e)| e.origin.as_deref() == Some(snapshot))
            .map(|(name, _)| name.as_str())
            .collect()
    }
}

fn inherited(name: &str, from: &str) -> Source {
    if name == from {
        Source::Local
    } else {
        Source::Inherited(from.into())
    }
}

/// One native property with its origin.
fn field(value: impl ToString, source: &Source) -> Value {
    let (kind, data) = match source {
        Source::Local => ("LOCAL", "-"),
        Source::Default => ("DEFAULT", "-"),
        Source::Inherited(from) => ("INHERITED", from.as_str()),
        _ => ("NONE", "-"),
    };
    json!({"value": value.to_string(), "source": {"type": kind, "data": data}})
}

fn plain(value: impl ToString) -> Value {
    field(value, &Source::None)
}

fn success(stdout: Vec<u8>) -> Run {
    Run::Success {
        stdout,
        stderr: Vec::new(),
    }
}

fn document(command: &str, section: &str, records: Map<String, Value>) -> Run {
    let version = json!({"command": command, "vers_major": 0, "vers_minor": 1});
    let doc = json!({"output_version": version, section: records});
    success(doc.to_string().into_bytes())
}

impl State {
    /// `zfs list` or `zfs get` records for the selected datasets.
    fn records(
        &self,
        select: impl Fn(&str) -> bool,
        properties: impl Fn(&str, &Entry) -> Value,
    ) -> Map<String, Value> {
        self.datasets
            .iter()
            .filter(|(name, _)| select(name))
            .map(|(name, entry)| {
                let mut properties = properties(name, entry);
                properties["guid"] = plain(entry.guid);
                let kind = entry.volume.map_or("FILESYSTEM", |_| "VOLUME");
                let record = json!({
                    "name": name,
                    "type": kind,
                    "pool": pool(name),
                    "properties": properties,
                });
                (name.clone(), record)
            })
            .collect()
    }

    /// Snapshot records of the selected datasets, or of one exact snapshot.
    fn snapshots(&self, anchor: &str, recursive: bool) -> Map<String, Value> {
        let (dataset, only) = match anchor.split_once('@') {
            Some((dataset, name)) => (dataset, Some(name)),
            None => (anchor, None),
        };
        self.datasets
            .iter()
            .filter(|(name, _)| name.as_str() == dataset || recursive && in_subtree(name, dataset))
            .flat_map(|(name, entry)| entry.snapshots.iter().map(move |(s, snap)| (name, s, snap)))
            .filter(|(_, component, _)| only.is_none_or(|only| only == component.as_str()))
            .map(|(name, component, snapshot)| {
                let full = format!("{name}@{component}");
                let clones = match self.clones(&full) {
                    clones if clones.is_empty() => "-".into(),
                    clones => clones.join(","),
                };
                let record = json!({
                    "name": full,
                    "type": "SNAPSHOT",
                    "pool": pool(name),
                    "dataset": name,
                    "snapshot_name": component,
                    "createtxg": snapshot.txg.to_string(),
                    "properties": {
                        "guid": plain(snapshot.guid),
                        "creation": plain(snapshot.created),
                        "clones": plain(clones),
                        "userrefs": plain(snapshot.holds),
                        "defer_destroy": plain("off"),
                    },
                });
                (full, record)
            })
            .collect()
    }

    fn list(&self) -> Run {
        let records = self.records(
            |_| true,
            |name, entry| {
                let (point, source) = self.mountpoint(name);
                let (kind, mounted, mountpoint, size) = match &entry.volume {
                    Some(size) => ("volume", "-", plain("-"), field(size, &Source::Local)),
                    None => {
                        let mounted = if self.mounted(name) { "yes" } else { "no" };
                        ("filesystem", mounted, field(point, &source), plain("-"))
                    }
                };
                json!({
                    "type": plain(kind),
                    "used": plain(self.used(name)),
                    "available": plain(self.available(name)),
                    "referenced": plain(entry.referenced),
                    "mounted": plain(mounted),
                    "mountpoint": mountpoint,
                    "volsize": size,
                })
            },
        );
        document("zfs list", "datasets", records)
    }

    fn setting(&self, name: &str, setting: Setting) -> Value {
        if !setting.applies(self.datasets[name].volume.is_some()) {
            return plain("-");
        }
        let (value, source) = self.value(name, setting);
        field(value, &source)
    }

    fn encryption(&self, name: &str) -> (Value, Value) {
        match self.key(name) {
            Some((_, loaded)) => (
                plain("aes-256-gcm"),
                plain(if loaded { "available" } else { "unavailable" }),
            ),
            None => (field("off", &Source::Default), plain("-")),
        }
    }

    fn properties(&self) -> Run {
        let records = self.records(
            |_| true,
            |name, _| {
                let (encryption, keystatus) = self.encryption(name);
                json!({
                    "compression": self.setting(name, Setting::Compression),
                    "quota": self.setting(name, Setting::Quota),
                    "encryption": encryption,
                    "keystatus": keystatus,
                })
            },
        );
        document("zfs get", "datasets", records)
    }

    fn settable(&self) -> Run {
        let records = self.records(
            |_| true,
            |name, _| {
                let fields: Map<_, _> = SETTINGS
                    .into_iter()
                    .map(|s| (s.name().to_owned(), self.setting(name, s)))
                    .collect();
                fields.into()
            },
        );
        document("zfs get", "datasets", records)
    }

    /// Like OpenZFS 2.4, which reports no source for them.
    fn default_quotas(&self) -> Run {
        let filesystem = |name: &str| self.datasets[name].volume.is_none();
        let records = self.records(filesystem,
            |name, _| {
                let field = |s: Setting| json!({"value": self.value(name, s).0, "source": {"type": "NONE", "data": "-"}});
                let fields = DEFAULT_QUOTAS.map(|s| (s.name().to_owned(), field(s)));
                Map::from_iter(fields).into()
            },
        );
        document("zfs get", "datasets", records)
    }

    fn all(&self, wanted: &str) -> Run {
        let filesystem = self
            .datasets
            .get(wanted)
            .is_some_and(|d| d.volume.is_none());
        let all = |name: &str, entry: &Entry| {
            let on = |yes: bool| if yes { "yes" } else { "no" };
            let (point, source) = self.mountpoint(name);
            let snapshots = entry.snapshots.values().map(|s| s.used).sum::<u64>();
            let mut all: Map<_, _> = SETTINGS
                .into_iter()
                .map(|s| (s.name().to_owned(), self.setting(name, s)))
                .collect();
            let mut add = |name: &str, value| all.insert(name.into(), value);
            add("mountpoint", field(point, &source));
            add(
                "mounted",
                plain(if filesystem {
                    on(self.mounted(name))
                } else {
                    "-"
                }),
            );
            add(
                "readonly",
                match entry.read_only {
                    true => json!({"value": "on", "source": {"type": "TEMPORARY", "data": "-"}}),
                    false => field("off", &Source::Default),
                },
            );
            add(
                "encryptionroot",
                plain(self.key(name).map_or("-", |(root, _)| root)),
            );
            add("referenced", plain(entry.referenced));
            add("available", plain(self.available(name)));
            add("usedbysnapshots", plain(snapshots));
            add("canmount", field("on", &Source::Default));
            add("casesensitivity", plain("sensitive"));
            add(
                "defaultuserquota",
                plain(self.value(name, Setting::DefaultUserQuota).0),
            );
            for (name, value) in &entry.other {
                if name == "readonly" && entry.read_only {
                    continue;
                }
                add(name, field(value, &Source::Local));
            }
            all.into()
        };
        document("zfs get", "datasets", self.records(|n| n == wanted, all))
    }

    fn keys(&self, wanted: &str) -> Run {
        let records = self.records(
            |name| pool(name) == wanted,
            |name, entry| {
                let key = self.key(name);
                let volume = entry.volume.is_some();
                json!({
                    "encryptionroot": plain(key.map_or("-", |(root, _)| root)),
                    "keystatus": self.encryption(name).1,
                    "keyformat": plain(if key.is_some() { "passphrase" } else { "none" }),
                    "keylocation": plain(match key {
                        Some((root, _)) if root == name => "prompt",
                        _ => "none",
                    }),
                    "mounted": plain(match (volume, self.mounted(name)) {
                        (true, _) => "-",
                        (false, true) => "yes",
                        (false, false) => "no",
                    }),
                    "mountpoint": plain(self.mountpoint(name).0),
                    "canmount": plain("on"),
                    "sharenfs": plain("off"),
                    "sharesmb": plain("off"),
                })
            },
        );
        document("zfs get", "datasets", records)
    }

    fn dependencies(&self, wanted: &str) -> Run {
        let mut records = self.records(
            |name| name == wanted,
            |name, entry| {
                let snapshots = entry.snapshots.values().map(|s| s.used).sum::<u64>();
                json!({
                    "origin": plain(entry.origin.as_deref().unwrap_or("-")),
                    "usedbysnapshots": plain(snapshots),
                    "usedbydataset": plain(entry.referenced),
                    "usedbychildren": plain(self.used(name) - entry.referenced - snapshots),
                    "usedbyrefreservation": plain(0),
                    "encryptionroot": plain(self.key(name).map_or("-", |(root, _)| root)),
                })
            },
        );
        records.extend(self.snapshots(wanted, false));
        document("zfs get", "datasets", records)
    }

    fn destroy_preview(&self, target: &str, recursive: bool) -> Run {
        let (dataset, component) = match target.split_once('@') {
            Some((dataset, component)) => (dataset, Some(component)),
            None => (target, None),
        };
        let mut lines = String::new();
        let mut reclaim = 0;
        for (name, entry) in &self.datasets {
            if name != dataset && !(recursive && in_subtree(name, dataset)) {
                continue;
            }
            for (snapshot, facts) in &entry.snapshots {
                if component.is_none_or(|c| c.split(',').any(|c| c == snapshot)) {
                    lines += &format!("destroy\t{name}@{snapshot}\n");
                    reclaim += facts.used;
                }
            }
            if component.is_none() {
                lines += &format!("destroy\t{name}\n");
            }
        }
        // Like OpenZFS, only a snapshot dry run estimates the space.
        if component.is_some() {
            lines += &format!("reclaim\t{reclaim}\n");
        }
        success(lines.into_bytes())
    }

    fn answer(&self, query: &Query) -> Run {
        match query {
            Query::DatasetList => self.list(),
            Query::Dataset(name) => only(self.list(), name),
            Query::DatasetProperties => self.properties(),
            Query::Settable => self.settable(),
            Query::SettableOf(name) => only(self.settable(), name),
            Query::DefaultQuotas(name) => only(self.default_quotas(), name),
            Query::Version => versions("zfs-2.3.9", "zfs-kmod-2.3.9"),
            Query::PoolList => pool_list(),
            Query::PoolStatus | Query::TaskStatus => self.status(),
            Query::TaskUnits => success(b"[]".to_vec()),
            Query::ZedHistory => zed_history(),
            Query::UnitHistory => unit_history(),
            Query::VolumeBlockSize(name) => {
                let size = |_: &str, entry: &Entry| json!({"volblocksize": plain(entry.block_size.unwrap_or(DEFAULT_VOLBLOCKSIZE))});
                document("zfs get", "datasets", self.records(|n| n == name, size))
            }
            Query::AllProperties(name) => self.all(name),
            Query::Rsync => success(b"rsync  version 3.4.1\n".to_vec()),
            // Nothing in this NAS has files.
            Query::Diff { .. } => success(Vec::new()),
            Query::PoolFeatures => features(self.trouble.physical_rewrite),
            Query::Snapshots(name) => document("zfs list", "datasets", self.snapshots(name, false)),
            Query::SnapshotTree(name) => {
                document("zfs list", "datasets", self.snapshots(name, true))
            }
            Query::SnapshotState { anchor, recursive } => {
                document("zfs list", "datasets", self.snapshots(anchor, *recursive))
            }
            Query::Bookmarks(_) => document("zfs list", "datasets", Map::new()),
            Query::Keys(pool) => self.keys(pool),
            Query::Dependencies(name) => self.dependencies(name),
            Query::Origin(name) => {
                let origin = |_: &str, entry: &Entry| json!({"origin": plain(entry.origin.as_deref().unwrap_or("-"))});
                document("zfs get", "datasets", self.records(|n| n == name, origin))
            }
            Query::DestroyPreview { target, recursive } => self.destroy_preview(target, *recursive),
        }
    }
}

fn pool(name: &str) -> &str {
    name.split('/').next().unwrap_or(name)
}

pub fn versions(userland: &str, kernel: &str) -> Run {
    let installed = [("userland", userland), ("kernel", kernel)];
    let installed = installed.map(|(part, version)| (part.to_owned(), json!(version)));
    document("zfs version", "zfs_version", Map::from_iter(installed))
}

fn features(physical_rewrite: bool) -> Run {
    let pools = POOLS
        .into_iter()
        .map(|(name, guid, ..)| {
            // The backup pool keeps an old compatibility set.
            let (compatibility, state) = match name {
                "demo-media" => ("off", "active"),
                _ => ("legacy", "disabled"),
            };
            let mut properties: Map<String, Value> = [
                "feature@encryption",
                "feature@large_blocks",
                "feature@lz4_compress",
                "feature@zstd_compress",
            ]
            .into_iter()
            .map(|flag| (flag.to_owned(), plain(state)))
            .collect();
            if physical_rewrite {
                properties.insert(PHYSICAL_REWRITE.into(), plain("enabled"));
            }
            properties.insert("guid".into(), plain(guid));
            properties.insert("compatibility".into(), plain(compatibility));
            properties.insert("readonly".into(), plain("off"));
            let record =
                json!({"name": name, "pool_guid": guid.to_string(), "properties": properties});
            (name.to_owned(), record)
        })
        .collect();
    document("zpool get", "pools", pools)
}

fn pool_list() -> Run {
    let pools = POOLS
        .into_iter()
        .map(|(name, guid, health, size, allocated)| {
            let record = json!({
                "name": name,
                "type": "POOL",
                "state": health,
                "pool_guid": guid.to_string(),
                "properties": {
                    "guid": plain(guid),
                    "health": plain(health),
                    "size": plain(size),
                    "allocated": plain(allocated),
                    "free": plain(size - allocated),
                },
            });
            (name.to_owned(), record)
        })
        .collect();
    document("zpool list", "pools", pools)
}

fn journal(lines: impl IntoIterator<Item = Value>) -> Run {
    let lines: Vec<_> = lines.into_iter().map(|line| line.to_string()).collect();
    success(lines.join("\n").into_bytes())
}

fn zed_history() -> Run {
    journal(
        [
            (1_797_460_001_u64, "scrub_start", "demo-backup", 12),
            (1_797_480_000, "scrub_finish", "demo-backup", 13),
            (1_797_550_000, "scrub_start", "demo-media", 14),
        ]
        .map(|(time, class, pool, eid)| {
            json!({
                "__REALTIME_TIMESTAMP": (time * 1_000_000).to_string(),
                "_UID": "0",
                "MESSAGE": format!("eid={eid} class={class} pool='{pool}'"),
            })
        }),
    )
}

fn unit_history() -> Run {
    journal([json!({
        "__REALTIME_TIMESTAMP": "1797460000000000",
        "_UID": "0",
        "_PID": "1",
        "MESSAGE_ID": "39f53479d3a045ac8e11786248231fbf",
        "MESSAGE": "Started zfs-scrub@demo-backup.service - zpool scrub on demo-backup.",
        "UNIT": "zfs-scrub@demo-backup.service",
    })])
}

impl State {
    fn status(&self) -> Run {
        let vdev =
            |name: &str, kind: &str, guid: u64, state: &str, children: Map<String, Value>| {
                let mut node = json!({
                    "name": name,
                    "vdev_type": kind,
                    "guid": guid.to_string(),
                    "class": "normal",
                    "state": state,
                    "read_errors": "0",
                    "write_errors": "0",
                    "checksum_errors": if state == "FAULTED" { "214" } else { "0" },
                });
                if children.is_empty() {
                    let part = if name.starts_with("nvme") { "p1" } else { "1" };
                    node["path"] = json!(format!("/dev/{name}{part}"));
                    node["trim_state"] = json!("UNTRIMMED");
                    node["trim_notsup"] = json!("0");
                } else {
                    node["vdevs"] = children.into();
                }
                (name.to_owned(), node)
            };
        let pools = POOLS
            .into_iter()
            .map(|(name, guid, health, _, total)| {
                let mirrors = MIRRORS.iter().filter(|(pool, ..)| *pool == name);
                let mirrors = mirrors.map(|(_, mirror, guid, disks)| {
                    let healthy = disks.iter().all(|(.., state)| *state == "ONLINE");
                    let disks = disks.map(|(n, g, s)| vdev(n, "disk", g, s, Map::new()));
                    let state = if healthy { "ONLINE" } else { "DEGRADED" };
                    vdev(mirror, "mirror", *guid, state, disks.into_iter().collect())
                });
                let root = vdev(name, "root", guid, health, mirrors.collect());
                let mut record = json!({
                    "name": name,
                    "state": health,
                    "pool_guid": guid.to_string(),
                    "vdevs": Map::from_iter([root]),
                    "error_count": "0",
                });
                if name == "demo-media" {
                    let single = |name: &str, guid| {
                        let (key, node) = vdev(name, "disk", guid, "ONLINE", Map::new());
                        Map::from_iter([(key, node)])
                    };
                    record["logs"] = single("nvme0n1", 3010).into();
                    record["l2cache"] = single("nvme1n1", 3011).into();
                    let spare = json!({
                        "name": "sdg", "vdev_type": "disk", "guid": "3012",
                        "path": "/dev/sdg1", "class": "spare", "state": "AVAIL",
                    });
                    record["spares"] = json!({ "sdg": spare });
                }
                if let Some(scrub) = self.scrubs.get(name) {
                    record["scan_stats"] = json!({
                        "function": "SCRUB",
                        "state": scrub.state,
                        "start_time": scrub.started.to_string(),
                        "end_time": scrub.ended.to_string(),
                        "to_examine": total.to_string(),
                        "issued": scrub.done(total).to_string(),
                        "errors": "0",
                        "scrub_pause": scrub.paused.to_string(),
                    });
                }
                (name.to_owned(), record)
            })
            .collect();
        document("zpool status", "pools", pools)
    }

    /// `zpool scrub`; everything else fails like an unsupported command.
    fn zpool(&mut self, args: &[&str]) -> bool {
        let (option, name) = match args {
            ["scrub", "--", pool] => (None, *pool),
            ["scrub", option @ ("-p" | "-s"), "--", pool] => (Some(*option), *pool),
            _ => return false,
        };
        let Some((name, .., total)) = POOLS.into_iter().find(|(pool, ..)| *pool == name) else {
            return false;
        };
        let current = self.scrubs.get(name).filter(|s| s.state == "SCANNING");
        let done = current.map(|s| s.done(total));
        let (state, ended, paused) = match (option, done) {
            (None, _) => ("SCANNING", 0, 0),
            (Some("-p"), Some(_)) => ("SCANNING", 0, now()),
            (Some(_), Some(_)) => ("CANCELED", now(), 0),
            (Some(_), None) => return false,
        };
        let next = Scrub {
            state,
            started: current.map_or_else(now, |s| s.started),
            ended,
            paused,
            done: done.unwrap_or(0),
            since: Instant::now(),
        };
        self.scrubs.insert(name, next);
        true
    }

    /// Change the state as `zfs` would change a pool; `false` for anything it would refuse.
    fn zfs(&mut self, args: &[&str]) -> bool {
        let Some(split) = args.iter().position(|a| *a == "--") else {
            return false;
        };
        let (options, operands) = (&args[1..split], &args[split + 1..]);
        let recursive = options.contains(&"-r");
        self.ran.push(args.join(" "));
        let line = args.join(" ");
        if self.trouble.commands.iter().any(|c| line.starts_with(c)) {
            return false;
        }
        match (args[0], operands) {
            ("rename", [name, to]) => match self.datasets.remove(*name) {
                Some(entry) if !self.datasets.contains_key(*to) => {
                    self.datasets.insert((*to).into(), entry);
                    true
                }
                _ => false,
            },
            ("mount", [name]) if !options.is_empty() => {
                let Some(entry) = self.datasets.get_mut(*name).filter(|d| !d.unmounted) else {
                    return false;
                };
                entry.read_only = options.contains(&"remount,ro");
                true
            }
            ("unmount", [_]) if self.trouble.busy > 0 => {
                self.trouble.busy -= 1;
                false
            }
            ("inherit", ["mountpoint", name]) => {
                let entry = self.datasets.get_mut(*name);
                entry.is_some_and(|entry| entry.mountpoint.take().is_some())
            }
            ("create", [name]) => self.create(options, name),
            ("snapshot", names) => {
                for full in names {
                    let Some((dataset, component)) = full.split_once('@') else {
                        return false;
                    };
                    for target in self.selected(dataset, recursive) {
                        self.snap(&target, component, now(), 0);
                    }
                }
                true
            }
            ("clone", [snapshot, name]) => {
                let source = snapshot.split('@').next().unwrap_or_default();
                let Some((volume, referenced)) =
                    self.datasets.get(source).map(|s| (s.volume, s.referenced))
                else {
                    return false;
                };
                let entry = self.add(*name, referenced);
                entry.volume = volume;
                entry.origin = Some((*snapshot).into());
                true
            }
            ("set", [assignment, name]) => {
                let Some((setting, value)) = parse(assignment) else {
                    let entry = self.datasets.get_mut(*name);
                    return entry.is_some_and(|entry| entry.keep(assignment));
                };
                // OpenZFS refuses a quota below the space in use.
                if setting == Setting::Quota
                    && value
                        .parse()
                        .is_ok_and(|quota: u64| quota < self.used(name))
                {
                    return false;
                }
                let entry = self.datasets.get_mut(*name);
                entry.is_some_and(|e| {
                    e.local.insert(setting, setting.native(value));
                    true
                })
            }
            ("inherit", [setting, name]) => {
                let Some(setting) = Setting::parse(setting) else {
                    return false;
                };
                for target in self.selected(name, recursive) {
                    if let Some(entry) = self.datasets.get_mut(&target) {
                        entry.local.remove(&setting);
                    }
                }
                true
            }
            ("destroy", [name]) => match name.split_once('@') {
                None => {
                    self.datasets.retain(|other, _| !in_subtree(other, name));
                    true
                }
                Some((dataset, component)) => {
                    for target in self.selected(dataset, recursive) {
                        if let Some(entry) = self.datasets.get_mut(&target) {
                            for name in component.split(',') {
                                entry.snapshots.remove(name);
                            }
                        }
                    }
                    true
                }
            },
            ("rollback", [name]) => {
                let Some((dataset, component)) = name.split_once('@') else {
                    return false;
                };
                let Some(entry) = self.datasets.get_mut(dataset) else {
                    return false;
                };
                let Some(kept) = entry.snapshots.get(component).map(|s| s.txg) else {
                    return false;
                };
                entry.snapshots.retain(|_, s| s.txg <= kept);
                true
            }
            (command, [name]) => {
                let Some(entry) = self.datasets.get_mut(*name) else {
                    return false;
                };
                match command {
                    "load-key" => entry.key = Some(true),
                    "unload-key" => entry.key = Some(false),
                    "change-key" => {}
                    "mount" => entry.unmounted = false,
                    "share" => return !entry.unmounted,
                    "unmount" => (entry.unmounted, entry.read_only) = (true, false),
                    _ => return false,
                }
                true
            }
            _ => false,
        }
    }

    fn create(&mut self, options: &[&str], name: &str) -> bool {
        let (mut volume, mut block_size, mut key) = (None, None, None);
        let mut local = BTreeMap::new();
        let mut others = Vec::new();
        for pair in options.chunks(2) {
            match pair {
                ["-V", size] => volume = size.parse().ok(),
                ["-b", size] => block_size = size.parse().ok(),
                ["-o", "encryption=on"] => key = Some(true),
                ["-o", option] => match parse(option) {
                    Some((setting, value)) => {
                        local.insert(setting, setting.native(value));
                    }
                    None if option.starts_with("key") => {}
                    None => others.push(*option),
                },
                _ => return false,
            }
        }
        let entry = self.add(name, 96 << 10);
        (entry.volume, entry.block_size, entry.key, entry.local) = (volume, block_size, key, local);
        // OpenZFS leaves it unmounted.
        entry.unmounted = others.contains(&"canmount=noauto");
        others.into_iter().all(|other| entry.keep(other))
    }

    fn selected(&self, name: &str, recursive: bool) -> Vec<String> {
        let names = self.datasets.keys();
        names
            .filter(|n| *n == name || recursive && in_subtree(n, name))
            .cloned()
            .collect()
    }
}

impl Entry {
    fn keep(&mut self, assignment: &str) -> bool {
        match assignment.split_once('=') {
            Some(("mountpoint", at)) => self.mountpoint = Some(at.into()),
            Some((name, value)) => {
                self.other.insert(name.into(), value.into());
            }
            None => return false,
        }
        true
    }
}

fn parse(assignment: &str) -> Option<(Setting, &str)> {
    let (name, value) = assignment.split_once('=')?;
    Some((Setting::parse(name)?, value))
}

impl Runner for Nas {
    async fn run(&self, query: Query) -> Run {
        self.state().answer(&query)
    }
}

impl Root for Nas {
    async fn status(&self) -> Run {
        self.state().status()
    }

    async fn zpool(&self, args: Vec<String>, _: &Writing) -> bool {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        self.state().zpool(&args)
    }

    async fn zfs(&self, args: Vec<String>, _: Option<&Passphrase>, _: &Writing) -> bool {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        self.state().zfs(&args)
    }

    async fn read(&self, query: Query) -> Run {
        self.state().answer(&query)
    }

    fn private_directory(&self, job: u64) -> Result<String, Reason> {
        Ok(format!("/run/zino/copy/{job}"))
    }

    async fn on_files(
        &self,
        command: FileCommand,
        source: &Mounted,
        job: &Running,
    ) -> Result<(), Reason> {
        let (time, result) = {
            let mut state = self.state();
            state.ran.push(match &command {
                FileCommand::Rewrite { physical: true } => format!("rewrite -P {}", source.at),
                FileCommand::Rewrite { physical: false } => format!("rewrite {}", source.at),
                FileCommand::Copy(to) => format!("copy {} {}", source.at, to.dataset),
                FileCommand::Compare(to) => format!("compare {} {}", source.at, to.dataset),
            });
            if let FileCommand::Copy(to) = &command {
                let bytes = state.datasets[&source.dataset].referenced;
                state.datasets.get_mut(&to.dataset).unwrap().referenced = bytes;
            }
            (state.trouble.time, state.trouble.files.map_or(Ok(()), Err))
        };
        let end = Instant::now() + time;
        while Instant::now() < end && !job.stopped() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        result
    }

    async fn smart(&self, path: String) -> Run {
        smart(&path)
    }

    async fn max_recordsize(&self) -> Option<u64> {
        Some(16 << 20)
    }
}

/// Shaped like smartctl 7.5: an aging hard disk, a sleeping one, an SSD and an NVMe drive.
fn smart(path: &str) -> Run {
    let test = |hours: u64, passed: bool| {
        let string = if passed {
            "Completed without error"
        } else {
            "Completed: read failure"
        };
        json!({
            "type": {"value": 2, "string": "Extended offline"},
            "status": {"value": if passed { 0 } else { 112 }, "string": string, "passed": passed},
            "lifetime_hours": hours,
        })
    };
    let attribute = |id: u8, name: &str, raw: &str| {
        json!({
            "id": id, "name": name, "value": 100, "worst": 98, "thresh": 10, "when_failed": "",
            "raw": {"value": 0, "string": raw},
        })
    };
    let mut doc = json!({
        "smartctl": {"version": [7, 5], "exit_status": 0},
        "serial_number": "EXAMPLE1001",
        "smart_support": {"available": true, "enabled": true},
        "smart_status": {"passed": true},
        "logical_block_size": 512,
        "temperature": {"current": 36},
        "power_on_time": {"hours": 31_240},
    });
    let pending = if path == "/dev/sda1" { "8" } else { "0" };
    let ata = json!({"table": [
        attribute(5, "Reallocated_Sector_Ct", "0"),
        attribute(9, "Power_On_Hours", "31240"),
        attribute(194, "Temperature_Celsius", "36 (Min/Max 19/47)"),
        attribute(197, "Current_Pending_Sector", pending),
        attribute(199, "UDMA_CRC_Error_Count", "0"),
    ]});
    match path {
        "/dev/sdb1" => {
            doc = json!({"smartctl": {"version": [7, 5], "exit_status": 3}});
        }
        path if path.starts_with("/dev/nvme") => {
            doc["nvme_smart_health_information_log"] = json!({
                "critical_warning": 0, "percentage_used": 4, "media_errors": 0,
                "data_units_written": 351_562_500,
            });
        }
        _ => {
            doc["ata_smart_attributes"] = ata;
            doc["ata_smart_self_test_log"] =
                json!({"extended": {"table": [test(31_096, true), test(30_424, true)]}});
        }
    }
    Run::Success {
        stdout: serde_json::to_vec(&doc).unwrap(),
        stderr: Vec::new(),
    }
}

/// The record of one dataset out of a reading of all.
pub fn only(run: Run, name: &str) -> Run {
    let Run::Success { stdout, stderr } = run else {
        return run;
    };
    let mut doc: Value = serde_json::from_slice(&stdout).unwrap();
    let records = doc["datasets"].as_object_mut().unwrap();
    records.retain(|dataset, _| dataset == name);
    if records.is_empty() {
        return Run::Error(ReadError::CommandFailed);
    }
    Run::Success {
        stdout: serde_json::to_vec(&doc).unwrap(),
        stderr,
    }
}

/// Steady load, as counters since the start.
impl Reader for Nas {
    fn read(&self, source: File) -> BoxFuture<'_, Result<String, ReadError>> {
        let ms = self.started.elapsed().as_millis() as u64;
        let text = match source {
            File::Arc => {
                let rows = [
                    ("hits", 974 * ms),
                    ("iohits", 0),
                    ("misses", 26 * ms),
                    ("size", 12 * GIB),
                    ("c", 14 * GIB),
                    ("c_max", 16 * GIB),
                ];
                let rows: Vec<_> = rows.iter().map(|(n, v)| format!("{n} 4 {v}")).collect();
                format!("9 1 0x01\nname type data\n{}", rows.join("\n"))
            }
            File::Stat => format!("cpu {} 0 {} {} 0 0 0 0\n", 15 * ms, 8 * ms, 77 * ms),
            File::PressureCpu => "some avg10=0.40 avg60=0.30 avg300=0.10 total=1\n".into(),
            File::PressureMemory => "some avg10=0.00 avg60=0.00 avg300=0.00 total=0\n\
                 full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
                .into(),
            File::PressureIo => "some avg10=6.20 avg60=5.00 avg300=4.00 total=9\n\
                 full avg10=5.80 avg60=4.60 avg300=3.70 total=8\n"
                .into(),
            File::Memory => {
                let kib = |gib: u64| gib << 20;
                format!("MemTotal: {} kB\nMemAvailable: {} kB\n", kib(32), kib(14))
            }
            File::NetDev => format!(
                "Inter-| Receive | Transmit\n face |bytes packets\n\
                 eth0: {} 0 0 0 0 0 0 0 {} 0 0 0 0 0 0 0\n",
                48 * MIB * ms / 1000,
                3 * MIB * ms / 1000
            ),
            File::DiskStats => {
                let disks = ["sda", "sdb", "sdc", "sdd", "sde", "sdf"]
                    .iter()
                    .enumerate();
                let mut lines: Vec<_> = disks
                    .map(|(i, name)| {
                        // Only the pool that is being scrubbed works.
                        let (mib, busy) = if i < 4 {
                            (100 + 5 * i as u64, 60)
                        } else {
                            (0, 0)
                        };
                        let sectors = 8 + mib * 2048 * ms / 1000;
                        let minor = 16 * i;
                        format!(
                            "8 {minor} {name} 1 0 {sectors} 1 0 0 0 0 0 {} 1",
                            busy * ms / 100
                        )
                    })
                    .collect();
                lines.push(format!("230 0 zd0 0 0 0 0 1 0 {} 1 0 0 0", 16 * ms / 1000));
                lines.join("\n")
            }
            File::Block => "sda 0 1\nsdb 0 1\nsdc 0 1\nsdd 0 1\nsde 0 1\nsdf 0 1\nzd0 0 0".into(),
            File::Interfaces => "eth0 1\nlo 0".into(),
        };
        Box::pin(std::future::ready(Ok(text)))
    }

    fn devices(&self, paths: Vec<String>) -> BoxFuture<'_, BTreeMap<String, Device>> {
        let known = paths.into_iter().filter_map(|path| {
            let node = path.strip_prefix("/dev/")?;
            let (name, media, inches, bytes) = match node.strip_suffix("p1") {
                Some(name) => (name, Media::Nvme, None, 256_060_514_304),
                None => match node.strip_suffix('1')? {
                    name @ ("sde" | "sdf") => (name, Media::Ssd, Some(25), 7_681_501_126_656),
                    name => (name, Media::Hdd, Some(35), 4_000_787_030_016),
                },
            };
            let device = Device {
                name: name.into(),
                media,
                inches,
                bytes: Some(bytes),
                model: Some("Invented disk".into()),
                serial: None,
            };
            Some((path, device))
        });
        Box::pin(std::future::ready(known.collect()))
    }
}

/// `serve` on `port` with a helper for [`GRANT`], whose socket lies in the new directory `dir`.
pub async fn open(verifier: impl Verifier, dir: &Path, port: u16) -> axum::Router {
    open_with(Arc::new(Nas::default()), verifier, dir, port).await
}

/// Like [`open`] with a NAS the test keeps.
pub async fn open_with(
    nas: Arc<Nas>,
    verifier: impl Verifier,
    dir: &Path,
    port: u16,
) -> axum::Router {
    std::fs::create_dir(dir).unwrap();
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    let grant = helper::resolve(&*nas, GRANT).await.unwrap();
    let listen = Listen {
        socket: dir.join("run").join("helper.sock"),
        operator: uid,
        directory_owner: uid,
        read_only: false,
        grants: Grants::dataset(grant),
    };
    let account = Account {
        uid,
        name: "alice".into(),
    };
    let reader = nas.clone();
    let app = App::with_reader(nas.clone(), verifier, account, port, IDLE, LIFETIME, reader);
    app.enable_writes(listen.socket.clone());
    tokio::spawn(app.clone().measure());
    let socket = helper::bind(&listen).unwrap();
    tokio::spawn(async move {
        helper::serve(&*nas, &listen, socket, std::future::pending(), |_| {}).await;
    });
    router(app)
}

impl Nas {
    pub fn trouble(&self, trouble: Trouble) {
        self.state().trouble = trouble;
    }

    pub fn ran(&self) -> Vec<String> {
        self.state().ran.clone()
    }

    /// Change the NAS as another terminal would.
    pub fn by_hand(&self, command: &str) -> bool {
        let args: Vec<_> = command.split(' ').collect();
        self.state().zfs(&args)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Default for Nas {
    fn default() -> Self {
        let mut state = State {
            datasets: BTreeMap::new(),
            next: 4000,
            // Long enough to see it at work in a browser.
            trouble: Trouble {
                time: Duration::from_secs(4),
                ..Trouble::default()
            },
            ran: Vec::new(),
            scrubs: BTreeMap::from([
                (
                    "demo-media",
                    Scrub {
                        state: "SCANNING",
                        started: 1_797_550_000,
                        ended: 0,
                        paused: 0,
                        done: 3 * TIB + 200 * GIB,
                        since: Instant::now(),
                    },
                ),
                (
                    "demo-backup",
                    Scrub {
                        state: "FINISHED",
                        started: 1_797_460_000,
                        ended: 1_797_480_000,
                        paused: 0,
                        done: 6 * TIB,
                        since: Instant::now(),
                    },
                ),
            ]),
        };
        seed(&mut state);
        Self {
            state: Mutex::new(state),
            started: Instant::now(),
        }
    }
}

/// Name below the pool and live data in GiB.
const MEDIA: [(&str, u64); 36] = [
    ("documents", 12),
    ("documents/family", 38),
    ("documents/finance", 9),
    ("documents/scans", 64),
    ("downloads", 86),
    ("exchange", 23),
    ("homes", 1),
    ("homes/alex", 210),
    ("homes/kim", 145),
    ("homes/sam", 88),
    ("library", 1),
    ("library/audiobooks", 118),
    ("library/films", 1420),
    ("library/music", 312),
    ("library/series", 1080),
    ("machines", 1),
    ("machines/build", 41),
    ("machines/home-assistant", 18),
    ("machines/mail", 27),
    ("machines/windows", 96),
    ("photos", 240),
    ("photos/2024", 170),
    ("photos/2025", 195),
    ("photos/raw", 410),
    ("private", 2),
    ("private/contracts", 3),
    ("private/journal", 1),
    ("projects", 4),
    ("projects/website", 6),
    ("projects/zino", 14),
    ("projects/zino-review", 1),
    ("timemachine", 1),
    ("timemachine/alex-laptop", 260),
    ("timemachine/kim-laptop", 190),
    ("vault", 7),
    ("vm", 20),
];

const BACKUP: [(&str, u64); 6] = [
    ("offsite", 1),
    ("offsite/databases", 74),
    ("replica", 1),
    ("replica/documents", 121),
    ("replica/homes", 440),
    ("replica/photos", 1015),
];

fn seed(state: &mut State) {
    let set = |state: &mut State, name: &str, setting: Setting, value: String| {
        if let Some(entry) = state.datasets.get_mut(name) {
            entry.local.insert(setting, value);
        }
    };
    state.add("demo-media", GIB).mountpoint = Some("/srv/media".into());
    for (name, gib) in MEDIA {
        state.add(format!("demo-media/{name}"), gib * GIB);
    }
    state.add("demo-backup", GIB).mountpoint = Some("none".into());
    for (name, gib) in BACKUP {
        state.add(format!("demo-backup/{name}"), gib * GIB);
    }
    for (name, setting, value) in [
        ("demo-media", Setting::Compression, "lz4".to_owned()),
        ("demo-media", Setting::Atime, "off".into()),
        ("demo-media/documents", Setting::Compression, "zstd".into()),
        (
            "demo-media/documents/scans",
            Setting::Quota,
            (200 * GIB).to_string(),
        ),
        (
            "demo-media/homes/alex",
            Setting::Quota,
            (500 * GIB).to_string(),
        ),
        (
            "demo-media/homes/kim",
            Setting::Quota,
            (500 * GIB).to_string(),
        ),
        (
            "demo-media/homes/sam",
            Setting::Quota,
            (250 * GIB).to_string(),
        ),
        ("demo-media/library", Setting::Recordsize, "1048576".into()),
        ("demo-media/photos", Setting::Quota, (3 * TIB).to_string()),
        ("demo-media/projects/zino", Setting::Atime, "on".into()),
        (
            "demo-media/timemachine",
            Setting::Reservation,
            (500 * GIB).to_string(),
        ),
        ("demo-backup/replica", Setting::Compression, "zstd".into()),
    ] {
        set(state, name, setting, value);
    }
    for (name, gib) in [
        ("machines/build", 80),
        ("machines/home-assistant", 32),
        ("machines/mail", 40),
        ("machines/windows", 120),
        ("vm", 64),
    ] {
        if let Some(entry) = state.datasets.get_mut(&format!("demo-media/{name}")) {
            entry.volume = Some(gib * GIB);
        }
    }
    for (name, loaded) in [("demo-media/private", false), ("demo-media/vault", true)] {
        if let Some(entry) = state.datasets.get_mut(name) {
            entry.key = Some(loaded);
        }
    }
    for (name, entry) in &mut state.datasets {
        entry.unmounted = in_subtree(name, "demo-media/private");
    }
    snapshots(state);
}

fn snapshots(state: &mut State) {
    state.snap(
        "demo-media/photos",
        "monthly-2026-11",
        TODAY - 17 * DAY,
        9 * GIB,
    );
    state.snap(
        "demo-media/photos",
        "weekly-2026-50",
        TODAY - 4 * DAY,
        2 * GIB,
    );
    state.snap("demo-media/photos", "daily", TODAY, GIB / 3);
    for name in [
        "documents/family",
        "documents/finance",
        "homes/alex",
        "homes/kim",
        "homes/sam",
        "projects/website",
        "vault",
    ] {
        for back in (0..7).rev() {
            let used = (back + 1) * GIB / 5;
            let day = format!("daily-2026-12-{:02}", 18 - back);
            state.snap(
                &format!("demo-media/{name}"),
                &day,
                TODAY - back * DAY,
                used,
            );
        }
    }
    let project = "demo-media/projects/zino";
    state.snap(project, "before-refactor", TODAY - 9 * DAY, GIB);
    state.snap(project, "release-check", TODAY - 2 * DAY, GIB / 4);
    if let Some(entry) = state.datasets.get_mut(project)
        && let Some(snapshot) = entry.snapshots.get_mut("release-check")
    {
        snapshot.holds = 1;
    }
    if let Some(entry) = state.datasets.get_mut("demo-media/projects/zino-review") {
        entry.origin = Some(format!("{project}@before-refactor"));
    }
    for name in ["documents", "homes", "photos"] {
        state.snap(
            &format!("demo-backup/replica/{name}"),
            "received-2026-12-17",
            TODAY - DAY,
            GIB,
        );
    }
}
