//! Datasets and snapshots: what they inherit and use, and how `zfs` changes them.

use std::collections::BTreeMap;

use super::pools::now;
use super::{Entry, Snapshot, State, TIB};
use zino_core::acl::Permissions;
use zino_core::change::{Owner, Setting, in_subtree};
use zino_core::dataset::Source;

impl State {
    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub(super) fn add(&mut self, name: impl Into<String>, referenced: u64) -> &mut Entry {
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
            top: Permissions::plain(Owner {
                uid: 0,
                gid: 0,
                mode: 0o755,
            }),
            snapshots: BTreeMap::new(),
            rolled_back: None,
        };
        // The planner refuses occupied names, so nothing is replaced here.
        self.datasets.entry(name.into()).or_insert(entry)
    }

    pub(super) fn snap(&mut self, dataset: &str, name: &str, created: u64, used: u64) {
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

    pub(super) fn value(&self, name: &str, setting: Setting) -> (String, Source) {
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
    pub(super) fn key<'a>(&'a self, name: &'a str) -> Option<(&'a str, bool)> {
        self.lineage(name)
            .find_map(|(root, entry)| Some((root, entry.key?)))
    }

    /// Who may use the filesystem that is mounted at `path`.
    pub(super) fn permissions(&self, path: &str) -> Option<Permissions> {
        let mut entries = self.datasets.iter();
        let (_, entry) = entries.find(|(name, entry)| {
            entry.volume.is_none() && self.mounted(name) && self.mountpoint(name).0 == path
        })?;
        Some(entry.top.clone())
    }

    /// One that nothing else of this NAS depends on, such as `acltype`.
    pub(super) fn other(&self, name: &str, property: &str, default: &str) -> (String, Source) {
        self.lineage(name)
            .find_map(|(from, entry)| {
                Some((entry.other.get(property)?.clone(), inherited(name, from)))
            })
            .unwrap_or((default.into(), Source::Default))
    }

    pub(super) fn mountpoint(&self, name: &str) -> (String, Source) {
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

    pub(super) fn mounted(&self, name: &str) -> bool {
        !self.datasets.get(name).is_some_and(|d| d.unmounted)
            && self.key(name).is_none_or(|(_, loaded)| loaded)
            && self.mountpoint(name).0.starts_with('/')
    }

    pub(super) fn used(&self, name: &str) -> u64 {
        self.datasets
            .iter()
            .filter(|(n, _)| in_subtree(n, name))
            .map(|(_, e)| e.referenced + e.snapshots.values().map(|s| s.used).sum::<u64>())
            .sum()
    }

    pub(super) fn available(&self, name: &str) -> u64 {
        let free = if in_subtree(name, "demo-media") { 7 } else { 2 } * TIB;
        self.lineage(name)
            .filter_map(|(n, entry)| {
                let quota: u64 = entry.local.get(&Setting::Quota)?.parse().ok()?;
                (quota > 0).then(|| quota.saturating_sub(self.used(n)))
            })
            .fold(free, u64::min)
    }

    pub(super) fn clones(&self, snapshot: &str) -> Vec<&str> {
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

impl State {
    /// Change the state as `zfs` would change a pool; `false` for anything it would refuse.
    pub(super) fn zfs(&mut self, args: &[&str]) -> bool {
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
            ("set", [setuid, devices, names @ ..]) if devices.starts_with("devices=") => {
                names.iter().all(|name| {
                    let entry = self.datasets.get_mut(*name);
                    entry.is_some_and(|entry| entry.keep(setuid) && entry.keep(devices))
                })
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
                    let entry = self.datasets.get_mut(*name);
                    return entry.is_some_and(|entry| entry.other.remove(*setting).is_some());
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
                entry.rolled_back = Some(kept);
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
        let top = self.trouble.top.clone();
        let entry = self.add(name, 96 << 10);
        entry.top = top.unwrap_or_else(|| entry.top.clone());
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
