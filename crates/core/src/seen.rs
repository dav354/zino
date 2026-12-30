//! Pools and disks that were here before, and the warnings that somebody muted (ADR 0061). This
//! only changes words on a page: no plan, grant or change may use it, and what the system says now
//! wins.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::discovery::{Topology, Vdev};
use crate::zpool::PoolSummary;

/// Pools beyond this number push out the one that was away the longest.
const MAX_POOLS: usize = 256;
/// Muted warnings beyond this number push out the one that ends first.
const MAX_MUTED: usize = 100;
/// Another format costs the memory, so change it only if an old file would mislead.
const VERSION: u32 = 1;

/// What a disk said about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub model: Option<String>,
    pub serial: Option<String>,
    pub bytes: Option<u64>,
}

/// A member of a pool, as it was when it last answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenDisk {
    pub identity: Identity,
    /// Seconds since the epoch.
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SeenPool {
    name: String,
    at: u64,
    /// It comes and goes, so its absence is no problem.
    away: bool,
    /// By the GUID of the device in the pool.
    disks: BTreeMap<u64, SeenDisk>,
}

/// A warning that nobody wants to see for a while.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Muted {
    /// Seconds since the epoch.
    pub until: u64,
    pub by: String,
    /// Empty if nobody gave one.
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    /// By the GUID of the pool.
    pools: BTreeMap<u64, SeenPool>,
    /// By what the warning says, see [`Seen::mute`].
    muted: BTreeMap<String, Muted>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    pools: BTreeMap<u64, SeenPool>,
    #[serde(default)]
    muted: BTreeMap<String, Muted>,
}

/// A pool that was imported before and is not now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub guid: u64,
    pub name: String,
    /// When it was last seen, in seconds since the epoch.
    pub at: u64,
    pub away: bool,
    /// Whether an imported pool has its name now.
    pub replaced: bool,
}

/// What a person says about a missing pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Do not warn, also when it comes and goes again.
    Away,
    /// Warn again.
    Expected,
    Forget,
}

impl Seen {
    pub fn parse(text: &[u8]) -> Result<Self, String> {
        let saved: Saved = serde_json::from_slice(text).map_err(|error| error.to_string())?;
        match saved.version {
            VERSION => Ok(Self {
                pools: saved.pools,
                muted: saved.muted,
            }),
            _ => Err("another version wrote the file".into()),
        }
    }

    pub fn text(&self) -> Vec<u8> {
        let saved = Saved {
            version: VERSION,
            pools: self.pools.clone(),
            muted: self.muted.clone(),
        };
        serde_json::to_vec(&saved).expect("maps with numbers as keys and plain values")
    }

    /// The device nodes of open disks whose identity is not known yet.
    pub fn unknown(&self, topology: &Topology) -> Vec<String> {
        let known: BTreeSet<_> = self
            .pools
            .values()
            .flat_map(|pool| pool.disks.keys())
            .collect();
        let disks = topology.pools.values().flat_map(disks).collect::<Vec<_>>();
        let new = disks.iter().filter(|(guid, _)| !known.contains(guid));
        new.filter_map(|(_, vdev)| Some(vdev.open_path()?.to_owned()))
            .collect()
    }

    /// Take in a complete list of the imported pools, with their devices and what the disks behind
    /// these device nodes say, as far as they are known. Returns whether more than times changed.
    pub fn note(
        &mut self,
        now: u64,
        pools: &[PoolSummary],
        topology: Option<&Topology>,
        identities: &BTreeMap<String, Identity>,
    ) -> bool {
        let here: BTreeSet<_> = pools.iter().map(|pool| pool.guid).collect();
        let mut changed = false;
        for pool in pools {
            let root = topology.and_then(|topology| topology.pools.get(&pool.name));
            let root = root.filter(|root| root.guid == pool.guid);
            if !self.pools.contains_key(&pool.guid) {
                // Without its devices nobody can tell a new pool from one with a new GUID.
                let Some(root) = root else {
                    continue;
                };
                let former = self.former(&pool.name, root, &here);
                let known = former.and_then(|guid| self.pools.remove(&guid));
                let new = SeenPool {
                    name: pool.name.clone(),
                    at: now,
                    away: false,
                    disks: BTreeMap::new(),
                };
                self.pools.insert(pool.guid, known.unwrap_or(new));
                changed = true;
            }
            let known = self
                .pools
                .get_mut(&pool.guid)
                .expect("known or inserted above");
            known.at = now;
            if known.name != pool.name {
                known.name.clone_from(&pool.name);
                changed = true;
            }
            if let Some(root) = root {
                changed |= known.note_disks(now, root, identities);
            }
        }
        while self.pools.len() > MAX_POOLS {
            let gone = self.pools.iter().filter(|(guid, _)| !here.contains(guid));
            let Some(oldest) = gone.min_by_key(|(_, pool)| pool.at).map(|(guid, _)| *guid) else {
                break;
            };
            self.pools.remove(&oldest);
            changed = true;
        }
        changed
    }

    /// The former GUID of a pool after `zpool reguid`, which keeps the name and the devices.
    fn former(&self, name: &str, root: &Vdev, here: &BTreeSet<u64>) -> Option<u64> {
        let members: BTreeSet<_> = disks(root).into_iter().map(|(guid, _)| guid).collect();
        let same = |(guid, pool): &(&u64, &SeenPool)| {
            !here.contains(guid)
                && pool.name == name
                && pool.disks.keys().any(|disk| members.contains(disk))
        };
        self.pools.iter().find(same).map(|(guid, _)| *guid)
    }

    /// Every known pool that is not among the imported ones, by name.
    pub fn missing(&self, pools: &[PoolSummary]) -> Vec<Missing> {
        let here = |guid| pools.iter().any(|pool| pool.guid == guid);
        let gone = self.pools.iter().filter(|(guid, _)| !here(**guid));
        let mut missing: Vec<_> = gone
            .map(|(guid, pool)| Missing {
                guid: *guid,
                name: pool.name.clone(),
                at: pool.at,
                away: pool.away,
                replaced: pools.iter().any(|other| other.name == pool.name),
            })
            .collect();
        missing.sort_by(|a, b| (&a.name, a.guid).cmp(&(&b.name, b.guid)));
        missing
    }

    /// A member of a pool by the GUID of the device.
    pub fn disk(&self, guid: u64) -> Option<&SeenDisk> {
        self.pools.values().find_map(|pool| pool.disks.get(&guid))
    }

    /// Mute the warning `key` until then. A key names all that makes the warning what it is, so a
    /// worse one has another key and shows.
    pub fn mute(&mut self, now: u64, key: String, muted: Muted) {
        self.muted.retain(|_, muted| muted.until > now);
        self.muted.insert(key, muted);
        while self.muted.len() > MAX_MUTED {
            let ends = self.muted.iter().min_by_key(|(_, muted)| muted.until);
            let first = ends.map(|(key, _)| key.clone()).expect("not empty");
            self.muted.remove(&first);
        }
    }

    pub fn unmute(&mut self, key: &str) {
        self.muted.remove(key);
    }

    pub fn muted(&self, now: u64, key: &str) -> Option<&Muted> {
        self.muted.get(key).filter(|muted| muted.until > now)
    }

    /// Returns whether the pool was known.
    pub fn judge(&mut self, guid: u64, verdict: Verdict) -> bool {
        if verdict == Verdict::Forget {
            return self.pools.remove(&guid).is_some();
        }
        let pool = self.pools.get_mut(&guid);
        pool.map(|pool| pool.away = verdict == Verdict::Away)
            .is_some()
    }
}

impl SeenPool {
    fn note_disks(
        &mut self,
        now: u64,
        root: &Vdev,
        identities: &BTreeMap<String, Identity>,
    ) -> bool {
        let members: BTreeMap<_, _> = disks(root).into_iter().collect();
        let before = self.disks.len();
        // A replaced disk is no longer a member.
        self.disks.retain(|guid, _| members.contains_key(guid));
        let mut changed = self.disks.len() != before;
        for (guid, vdev) in members {
            let Some(new) = vdev.open_path().and_then(|path| identities.get(path)) else {
                continue;
            };
            let known = self.disks.get(&guid);
            let former = known.map(|disk| disk.identity.clone()).unwrap_or_default();
            // The device of a pool is always the same disk, which may not say everything each time.
            let identity = Identity {
                model: new.model.clone().or(former.model),
                serial: new.serial.clone().or(former.serial),
                bytes: new.bytes.or(former.bytes),
            };
            changed |= known.is_none_or(|disk| disk.identity != identity);
            self.disks.insert(guid, SeenDisk { identity, at: now });
        }
        changed
    }
}

/// The disks below a device, by GUID.
fn disks(vdev: &Vdev) -> Vec<(u64, &Vdev)> {
    let below = vdev.vdevs.values().flat_map(disks);
    let own = (vdev.vdev_type == "disk").then_some((vdev.guid, vdev));
    own.into_iter().chain(below).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn pool(name: &str, guid: u64) -> PoolSummary {
        PoolSummary {
            guid,
            name: name.into(),
            health: "ONLINE".into(),
            size_bytes: 2,
            allocated_bytes: 1,
            free_bytes: 1,
        }
    }

    /// A pool of single disks, each with its GUID, state and device node.
    fn root(name: &str, guid: u64, disks: &[(u64, &str, &str)]) -> (String, Vdev) {
        let vdevs = disks.iter().map(|(guid, state, path)| {
            let name = format!("disk-{guid}");
            let disk = json!({ "name": name, "guid": guid.to_string(), "vdev_type": "disk", "state": state, "path": path });
            (name, disk)
        });
        let vdevs: serde_json::Map<_, _> = vdevs.collect();
        let root = json!({ "name": name, "guid": guid.to_string(), "vdev_type": "root", "state": "ONLINE", "vdevs": vdevs });
        (name.into(), serde_json::from_value(root).unwrap())
    }

    fn topology(pools: impl IntoIterator<Item = (String, Vdev)>) -> Topology {
        Topology {
            pools: pools.into_iter().collect(),
            ..Topology::default()
        }
    }

    fn says(path: &str, serial: Option<&str>) -> BTreeMap<String, Identity> {
        let identity = Identity {
            model: Some("Disk".into()),
            serial: serial.map(Into::into),
            bytes: Some(4),
        };
        [(path.into(), identity)].into()
    }

    fn missing(seen: &Seen, pools: &[PoolSummary]) -> Vec<(String, u64, bool)> {
        let missing = seen.missing(pools).into_iter();
        missing
            .map(|pool| (pool.name, pool.at, pool.replaced))
            .collect()
    }

    /// `tank` and `usb` with one disk each, last seen at 100.
    fn two() -> Seen {
        let mut seen = Seen::default();
        let found = topology([
            root("tank", 1, &[(11, "ONLINE", "/dev/sda1")]),
            root("usb", 2, &[(21, "ONLINE", "/dev/sdb1")]),
        ]);
        assert_eq!(seen.unknown(&found), ["/dev/sda1", "/dev/sdb1"]);
        let pools = [pool("tank", 1), pool("usb", 2)];
        let mut identities = says("/dev/sda1", Some("A1"));
        identities.extend(says("/dev/sdb1", Some("B1")));
        assert!(seen.note(100, &pools, Some(&found), &identities));
        assert!(seen.unknown(&found).is_empty());
        assert!(!seen.note(100, &pools, Some(&found), &BTreeMap::new()));
        seen
    }

    #[test]
    fn a_missing_pool_stays_known_until_it_returns() {
        let mut seen = two();
        let tank = [pool("tank", 1)];
        assert!(!seen.note(200, &tank, None, &BTreeMap::new()));
        assert_eq!(missing(&seen, &tank), [("usb".into(), 100, false)]);
        assert_eq!(missing(&seen, &[]).len(), 2);
        // It returns under another name.
        let both = [pool("tank", 1), pool("backup", 2)];
        assert!(seen.note(300, &both, None, &BTreeMap::new()));
        assert!(missing(&seen, &both).is_empty());
        assert_eq!(missing(&seen, &tank), [("backup".into(), 300, false)]);
    }

    #[test]
    fn a_new_guid_is_the_same_pool_only_with_a_former_disk() {
        let mut seen = two();
        let renewed = topology([root("tank", 5, &[(11, "ONLINE", "/dev/sda1")])]);
        let pools = [pool("tank", 5), pool("usb", 2)];
        // Its devices could not be read, so nobody knows yet.
        assert!(!seen.note(200, &pools, None, &BTreeMap::new()));
        assert!(seen.note(200, &pools, Some(&renewed), &BTreeMap::new()));
        assert!(missing(&seen, &pools).is_empty());
        assert!(seen.disk(11).is_some());

        let mut seen = two();
        let other = topology([root("tank", 5, &[(12, "ONLINE", "/dev/sdc1")])]);
        seen.note(200, &pools, Some(&other), &BTreeMap::new());
        assert_eq!(missing(&seen, &pools), [("tank".into(), 100, true)]);
    }

    #[test]
    fn a_verdict_outlives_an_import() {
        let mut seen = two();
        let (tank, both) = ([pool("tank", 1)], [pool("tank", 1), pool("usb", 2)]);
        let away = |seen: &Seen| seen.missing(&tank)[0].away;
        assert!(!away(&seen));
        assert!(seen.judge(2, Verdict::Away));
        seen.note(200, &both, None, &BTreeMap::new());
        seen.note(300, &tank, None, &BTreeMap::new());
        assert!(away(&seen));
        assert!(seen.judge(2, Verdict::Expected));
        assert!(!away(&seen));
        assert!(seen.judge(2, Verdict::Forget));
        assert!(missing(&seen, &tank).is_empty());
        for verdict in [Verdict::Away, Verdict::Expected, Verdict::Forget] {
            assert!(!seen.judge(2, verdict), "{verdict:?}");
        }
    }

    #[test]
    fn a_dead_disk_keeps_its_identity_and_a_replaced_one_is_forgotten() {
        let mut seen = two();
        let pools = [pool("tank", 1)];
        let serial = |seen: &Seen| {
            let disk = seen.disk(11)?;
            Some((disk.identity.serial.clone()?, disk.at))
        };
        // Another disk has the former device node now.
        let dead = topology([root("tank", 1, &[(11, "UNAVAIL", "/dev/sda1")])]);
        assert!(seen.unknown(&dead).is_empty());
        let other = says("/dev/sda1", Some("C3"));
        assert!(!seen.note(200, &pools, Some(&dead), &other));
        assert_eq!(serial(&seen), Some(("A1".into(), 100)));
        // Once it answers without its serial number.
        let back = topology([root("tank", 1, &[(11, "ONLINE", "/dev/sdx1")])]);
        assert!(!seen.note(300, &pools, Some(&back), &says("/dev/sdx1", None)));
        assert_eq!(serial(&seen), Some(("A1".into(), 300)));

        let replaced = topology([root("tank", 1, &[(12, "ONLINE", "/dev/sdc1")])]);
        assert!(seen.note(400, &pools, Some(&replaced), &BTreeMap::new()));
        assert_eq!(serial(&seen), None);
        assert!(seen.disk(21).is_some(), "another pool keeps its disks");
    }

    #[test]
    fn the_file_comes_back_and_a_damaged_one_is_refused() {
        let mut seen = two();
        seen.judge(2, Verdict::Away);
        let text = String::from_utf8(seen.text()).unwrap();
        assert_eq!(Seen::parse(text.as_bytes()), Ok(seen));
        for bad in [
            "",
            "{}",
            &text[..text.len() - 1],
            &text.replace(r#""version":1"#, r#""version":2"#),
        ] {
            assert!(Seen::parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_muted_warning_returns_when_its_time_is_up() {
        let until = |until| Muted {
            until,
            by: "ada".into(),
            reason: String::new(),
        };
        let mut seen = Seen::default();
        seen.mute(100, "full:1:80".into(), until(200));
        assert!(seen.muted(199, "full:1:80").is_some());
        assert!(seen.muted(200, "full:1:80").is_none());
        assert!(seen.muted(100, "full:1:90").is_none(), "a worse one shows");
        assert_eq!(Seen::parse(&seen.text()), Ok(seen.clone()));
        seen.unmute("full:1:80");
        assert_eq!(seen, Seen::default());

        for n in 0..=MAX_MUTED as u64 {
            seen.mute(100, format!("{n}"), until(300 + n));
        }
        assert!(seen.muted(100, "0").is_none() && seen.muted(100, "1").is_some());
        // An ended one makes room first.
        seen.mute(301, "new".into(), until(302));
        assert_eq!(seen.muted.len(), MAX_MUTED);
        assert!(seen.muted(301, "2").is_some() && seen.muted(301, "new").is_some());
    }

    #[test]
    fn a_file_from_before_warnings_could_be_muted_still_counts() {
        let text = String::from_utf8(two().text()).unwrap();
        let old = text.replace(r#","muted":{}"#, "");
        assert_ne!(old, text);
        assert_eq!(Seen::parse(old.as_bytes()), Ok(two()));
    }

    #[test]
    fn many_pools_push_out_the_one_that_is_gone_the_longest() {
        let mut seen = Seen::default();
        for n in 0..=MAX_POOLS as u64 {
            let name = format!("p{n}");
            let found = topology([root(&name, n + 1, &[(n + 1000, "ONLINE", "/dev/sda1")])]);
            seen.note(n, &[pool(&name, n + 1)], Some(&found), &BTreeMap::new());
        }
        let known = missing(&seen, &[]);
        assert_eq!(known.len(), MAX_POOLS);
        assert!(!known.iter().any(|(name, ..)| name == "p0"));
        // All of them at once are more, and none of these may go.
        let all: Vec<_> = (0..=MAX_POOLS as u64)
            .map(|n| pool(&format!("p{n}"), n + 1))
            .collect();
        let found = topology([root("p0", 1, &[])]);
        seen.note(999, &all, Some(&found), &BTreeMap::new());
        assert_eq!(missing(&seen, &[]).len(), MAX_POOLS + 1);
    }
}
