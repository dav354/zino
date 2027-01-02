//! The JSON that `zfs` and `zpool` print about this NAS.

use serde_json::{Map, Value, json};

use super::pools::{features, pool_list, unit_history, zed_history};
use super::{Entry, State};
use zino_core::change::{DEFAULT_QUOTAS, DEFAULT_VOLBLOCKSIZE, SETTINGS, Setting, in_subtree};
use zino_core::dataset::Source;
use zino_core::query::{Query, Run};
use zino_core::zpool::ReadError;

/// One native property with its origin.
pub(super) fn field(value: impl ToString, source: &Source) -> Value {
    let (kind, data) = match source {
        Source::Local => ("LOCAL", "-"),
        Source::Default => ("DEFAULT", "-"),
        Source::Inherited(from) => ("INHERITED", from.as_str()),
        _ => ("NONE", "-"),
    };
    json!({"value": value.to_string(), "source": {"type": kind, "data": data}})
}

pub(super) fn plain(value: impl ToString) -> Value {
    field(value, &Source::None)
}

pub(super) fn success(stdout: Vec<u8>) -> Run {
    Run::Success {
        stdout,
        stderr: Vec::new(),
    }
}

pub(super) fn document(command: &str, section: &str, records: Map<String, Value>) -> Run {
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
                        "used": plain(snapshot.used),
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

    pub(super) fn answer(&self, query: &Query) -> Run {
        match query {
            Query::DatasetList => self.list(),
            Query::Dataset(name) => only(self.list(), name),
            Query::DatasetProperties => self.properties(),
            Query::Settable => self.settable(),
            Query::SettableOf(name) => only(self.settable(), name),
            Query::DefaultQuotas(name) => only(self.default_quotas(), name),
            Query::Version => versions("zfs-2.3.9", "zfs-kmod-2.3.9"),
            Query::PoolList => pool_list(self.drives),
            Query::PoolStatus | Query::TaskStatus => self.status(),
            Query::TaskUnits => success(b"[]".to_vec()),
            Query::ZedHistory => zed_history(),
            Query::UnitHistory => unit_history(),
            Query::SystemdVersion => success(b"systemd 257 (257.9-1~deb13u1)\n+PAM\n".to_vec()),
            Query::SambaVersion => success(b"Version 4.22.4-Debian\n".to_vec()),
            Query::SupportUnits => success(include_bytes!("support-units.txt").to_vec()),
            Query::OwnJournal => super::pools::own_journal(),
            Query::ScheduleUnits => super::schedules::units(self),
            Query::SnapshotUnits => success(self.snapshots.units().into_bytes()),
            Query::SelfTestUnits(timers) => success(self.self_tests.units(timers).into_bytes()),
            Query::PoolTimers(names) => super::schedules::pool_timers(self, names),
            Query::ScheduleTimes => super::schedules::times(self),
            Query::ScheduleProperties => self.schedule_properties(),
            Query::Calendar(_) | Query::CalendarAhead(_) | Query::CalendarSince { .. } => {
                super::super::timers::calendar(query).unwrap()
            }
            Query::VolumeBlockSize(name) => {
                let size = |_: &str, entry: &Entry| json!({"volblocksize": plain(entry.block_size.unwrap_or(DEFAULT_VOLBLOCKSIZE))});
                document("zfs get", "datasets", self.records(|n| n == name, size))
            }
            Query::AllProperties(name) => self.all(name),
            Query::Written {
                dataset,
                properties,
            } => {
                let key = properties.rsplit(',').next().unwrap();
                let written = |_: &str, entry: &Entry| {
                    let since = &entry.snapshots[key.strip_prefix("written@").unwrap()];
                    let same = entry.rolled_back == Some(since.txg);
                    json!({
                        "referenced": plain(entry.referenced),
                        key: plain(if same { 0 } else { 4096 }),
                    })
                };
                document(
                    "zfs get",
                    "datasets",
                    self.records(|n| n == dataset, written),
                )
            }
            Query::Samba => self.samba.read(),
            Query::NfsSetting(key) => self.exports.setting(key),
            Query::Connections => success(super::shares::CONNECTIONS.into()),
            Query::SmbAccounts => self.samba.listed(),
            Query::SmbMinimum => self.samba.minimum(),
            Query::Users => success(self.people.0.clone().into()),
            Query::Groups => success(self.people.1.clone().into()),
            Query::Sharing => {
                let sharing = |name: &str, entry: &Entry| {
                    let nfs = if name == "demo-media/library/series" {
                        "ro=@10.20.0.0/24"
                    } else {
                        "off"
                    };
                    let own = |property| {
                        let (value, source) = self.other(name, property, "on");
                        field(value, &source)
                    };
                    json!({
                        "canmount": plain(entry.other.get("canmount").map_or("on", String::as_str)),
                        "sharenfs": plain(nfs),
                        "sharesmb": plain("off"),
                        "setuid": own("setuid"),
                        "devices": own("devices"),
                    })
                };
                let filesystem = |name: &str| self.datasets[name].volume.is_none();
                document("zfs get", "datasets", self.records(filesystem, sharing))
            }
            Query::AclTypes(root) => {
                let types = |name: &str, _: &Entry| {
                    let (value, source) = self.other(name, "acltype", "off");
                    json!({"acltype": field(value, &source)})
                };
                let filesystem =
                    |name: &str| in_subtree(name, root) && self.datasets[name].volume.is_none();
                document("zfs get", "datasets", self.records(filesystem, types))
            }
            Query::Rsync => success(b"rsync  version 3.4.1\n".to_vec()),
            // Nothing in this NAS has files.
            Query::Diff { .. } => success(Vec::new()),
            Query::PoolFeatures => features(self.trouble.physical_rewrite, self.drives),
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
            Query::ParameterMeanings => success(super::module::output("meaning").into()),
            Query::ParameterOptions => unreachable!("the module answers it"),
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
