//! Synthetic datasets in memory that answer the fixed queries as OpenZFS would.
//!
//! The demo plans with the same code as `serve`, but every reading comes from
//! here and an applied plan changes only this state. No process, socket or file
//! is involved; a query without a synthetic answer is unavailable.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use serde_json::{Map, Value, json};

use super::{GIB, TIB};
use crate::change::{DestructiveAction, KeyAction, PropertyAction, SETTINGS, Setting, in_subtree};
use crate::dataset::Source;
use crate::host::{Query, Run, Runner};
use crate::preview::Work;
use crate::zpool::ReadError;

/// The subtree in which the demo simulates changes.
pub(crate) const GRANT: &str = "demo-media";

/// Midnight before the synthetic scrub; every snapshot time derives from it.
const TODAY: u64 = 1_797_552_000;
const DAY: u64 = 86_400;

pub(crate) struct Storage(Mutex<State>);

struct State {
    datasets: BTreeMap<String, Entry>,
    /// The next GUID and transaction group.
    next: u64,
}

struct Entry {
    guid: u64,
    /// Space of the live data alone; children and snapshots are added on reading.
    referenced: u64,
    /// The size of a volume; `None` for a filesystem.
    volume: Option<u64>,
    mountpoint: Option<&'static str>,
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
            mountpoint: None,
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
            Setting::Quota | Setting::Reservation => "0",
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
                let point = entry.mountpoint?;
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
        self.key(name).is_none_or(|(_, loaded)| loaded) && self.mountpoint(name).0.starts_with('/')
    }

    fn used(&self, name: &str) -> u64 {
        self.datasets
            .iter()
            .filter(|(n, _)| in_subtree(n, name))
            .map(|(_, e)| e.referenced + e.snapshots.values().map(|s| s.used).sum::<u64>())
            .sum()
    }

    fn available(&self, name: &str) -> u64 {
        let free = if in_subtree(name, GRANT) { 7 } else { 2 } * TIB;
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
                json!({
                    "origin": plain(entry.origin.as_deref().unwrap_or("-")),
                    "usedbysnapshots": plain(entry.snapshots.values().map(|s| s.used).sum::<u64>()),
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
                if component.is_none_or(|c| c == snapshot) {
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
            Query::DatasetProperties => self.properties(),
            Query::Settable => self.settable(),
            Query::PoolFeatures => features(),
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
            _ => Run::Error(ReadError::Unavailable),
        }
    }
}

fn pool(name: &str) -> &str {
    name.split('/').next().unwrap_or(name)
}

fn features() -> Run {
    let pools = super::features()
        .into_iter()
        .map(|(guid, pool)| {
            let mut properties: Map<String, Value> = pool
                .flags
                .into_iter()
                .map(|(flag, state)| (flag, plain(state)))
                .collect();
            properties.insert("guid".into(), plain(guid));
            for (key, value) in [
                ("compatibility", pool.compatibility),
                ("readonly", pool.readonly),
            ] {
                properties.extend(value.map(|v| (key.to_owned(), plain(v))));
            }
            let record =
                json!({"name": pool.name, "pool_guid": guid.to_string(), "properties": properties});
            (pool.name, record)
        })
        .collect();
    document("zpool get", "pools", pools)
}

impl Runner for Storage {
    async fn run(&self, query: Query) -> Run {
        self.state().answer(&query)
    }
}

impl Storage {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn read(&self, query: &Query) -> Run {
        self.state().answer(query)
    }

    /// Change the synthetic state as the reviewed command would change a pool.
    pub(crate) fn apply(&self, work: &Work) {
        let state = &mut *self.state();
        match work {
            Work::Create { plan, .. } => {
                let entry = state.add(&plan.name, 96 << 10);
                entry.volume = plan.volume.map(|v| v.size);
                entry.key = plan.encrypted.then_some(true);
                entry.local = plan.properties.iter().cloned().collect();
            }
            Work::Snapshot(plan) => {
                for target in &plan.targets {
                    // Synthetic time moves with the state, never with the host clock.
                    let created = TODAY + DAY / 2 + state.next;
                    state.snap(&target.name, &plan.name, created, 0);
                }
            }
            Work::Clone(plan) => {
                let source = state.datasets.get(&plan.source.name);
                let volume = source.and_then(|s| s.volume);
                let referenced = source.map_or(0, |s| s.referenced);
                let entry = state.add(&plan.name, referenced);
                entry.volume = volume;
                entry.origin = Some(plan.snapshot.name.clone());
            }
            Work::Property(plan) => {
                let recursive = plan.action == PropertyAction::Reset;
                for (name, entry) in &mut state.datasets {
                    if *name != plan.dataset && !(recursive && in_subtree(name, &plan.dataset)) {
                        continue;
                    }
                    match plan.action.value() {
                        Some(value) => {
                            entry.local.insert(plan.setting, plan.setting.native(value));
                        }
                        None => {
                            entry.local.remove(&plan.setting);
                        }
                    }
                }
            }
            Work::Key(plan) => {
                if let Some(entry) = state.datasets.get_mut(&plan.name) {
                    entry.key = Some(plan.action != KeyAction::Unload);
                }
            }
            Work::Destructive(plan) => match &plan.action {
                DestructiveAction::Dataset(name) => {
                    state.datasets.remove(name);
                }
                DestructiveAction::Snapshots { .. } | DestructiveAction::Rollback(_) => {
                    for (name, entry) in &mut state.datasets {
                        entry.snapshots.retain(|component, _| {
                            let full = format!("{name}@{component}");
                            !plan.snapshots.iter().any(|gone| gone.name == full)
                        });
                    }
                }
            },
            // The demo has no files, so no restore can be planned.
            Work::Restore(_) => {}
        }
    }
}

impl Default for Storage {
    fn default() -> Self {
        let mut state = State {
            datasets: BTreeMap::new(),
            next: 4000,
        };
        seed(&mut state);
        Self(Mutex::new(state))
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
    ("projects/zfsui", 14),
    ("projects/zfsui-review", 1),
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
    state.add("demo-media", GIB).mountpoint = Some("/srv/media");
    for (name, gib) in MEDIA {
        state.add(format!("demo-media/{name}"), gib * GIB);
    }
    state.add("demo-backup", GIB).mountpoint = Some("none");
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
        ("demo-media/projects/zfsui", Setting::Atime, "on".into()),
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
    let project = "demo-media/projects/zfsui";
    state.snap(project, "before-refactor", TODAY - 9 * DAY, GIB);
    state.snap(project, "release-check", TODAY - 2 * DAY, GIB / 4);
    if let Some(entry) = state.datasets.get_mut(project)
        && let Some(snapshot) = entry.snapshots.get_mut("release-check")
    {
        snapshot.holds = 1;
    }
    if let Some(entry) = state.datasets.get_mut("demo-media/projects/zfsui-review") {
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
