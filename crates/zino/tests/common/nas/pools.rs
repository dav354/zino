//! Pools, their disks and scrubs, and the journal about them.

use std::collections::BTreeMap;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use super::documents::{document, plain, success};
use super::{MIB, Scrub, State, TIB, Trouble, drives};
use zino_core::change::PHYSICAL_REWRITE;
use zino_core::query::Run;
use zino_core::upgrade;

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

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl State {
    pub(super) fn status(&self) -> Run {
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
                    // The hard disks of demo-backup.
                    let hard = matches!(name, "sde" | "sdf");
                    node["trim_notsup"] = json!(if hard { "1" } else { "0" });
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
            .chain(
                self.drives
                    .then(|| drives::status(self.dead))
                    .into_iter()
                    .flatten(),
            )
            .collect();
        document("zpool status", "pools", pools)
    }

    /// `zpool scrub`; everything else fails like an unsupported command.
    pub(super) fn zpool(&mut self, args: &[&str]) -> bool {
        let (option, name) = match args {
            ["upgrade", "demo-media"] => {
                self.ran.push(args.join(" "));
                let all = self.lacks.len();
                let enabled = self.trouble.upgrade.unwrap_or(all);
                self.lacks.drain(..enabled.min(all));
                return enabled >= all;
            }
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
}

fn pools(drives: bool) -> impl Iterator<Item = (&'static str, u64, &'static str, u64, u64)> {
    let more = drives.then_some(drives::POOLS).into_iter().flatten();
    POOLS.into_iter().chain(more)
}

/// In the order in which `zpool` enables them.
pub(super) const LACKS: [&str; 3] = ["head_errlog", "raidz_expansion", "fast_dedup"];

impl State {
    pub(super) fn host_features(&self) -> upgrade::Host {
        let old = "encryption large_blocks lz4_compress zstd_compress";
        let about = |(name, text, at_once): (&str, &str, bool)| {
            let text = text.into();
            (name.to_owned(), upgrade::About { text, at_once })
        };
        let lists = [
            ("openzfs-2.1-linux", format!("{old}\n")),
            ("openzfs-2.2", format!("{old} head_errlog\n")),
            ("openzfs-2.3", format!("{old} {}\n", LACKS.join(" "))),
        ];
        let lists = lists.map(|(file, text)| (file.to_owned(), text));
        let about = [
            ("fast_dedup", "Support for advanced deduplication", false),
            (
                "head_errlog",
                "Support for per-dataset on-disk error logs.",
                true,
            ),
            ("raidz_expansion", "Support for raidz expansion", false),
        ]
        .map(about);
        upgrade::Host {
            about: Ok(about.into()),
            own: Ok(BTreeMap::new()),
            shipped: Ok(lists.into()),
            mounts: Ok(match self.boot {
                Some(dataset) => format!("/dev/sda2 / ext4 rw 0 0\n{dataset} /boot zfs rw 0 0\n"),
                None => "/dev/sda2 / ext4 rw 0 0\n".into(),
            }),
        }
    }

    pub(super) fn features(&self) -> Run {
        let lacks = |name: &str| self.lacks.iter().any(|lacks| lacks == name);
        features(&self.trouble, self.drives, lacks)
    }
}

fn features(trouble: &Trouble, drives: bool, lacks: impl Fn(&str) -> bool) -> Run {
    let (physical_rewrite, suspended) = (trouble.physical_rewrite, trouble.suspended);
    let pools = pools(drives)
        .map(|(name, guid, health, ..)| {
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
            for feature in LACKS {
                let state = match name == "demo-media" && !lacks(feature) {
                    true => "enabled",
                    false => "disabled",
                };
                properties.insert(format!("feature@{feature}"), plain(state));
            }
            let health = match name == "demo-media" && suspended {
                true => "SUSPENDED",
                false => health,
            };
            properties.insert("health".into(), plain(health));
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

pub(super) fn pool_list(drives: bool) -> Run {
    let pools = pools(drives)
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

/// What the services of this NAS wrote, also about what is gone by now.
pub(super) fn own_journal() -> Run {
    let lines = [
        "Started zino-helper.service - Zino helper, which checks passwords.",
        "2026-12-29T22:00:00Z person=ada op=dataset.set dataset=demo-media/photos property=atime result=done",
        "2026-12-29T22:00:05Z person=alex op=dataset.destroy target=demo-media/secret-plans\\x20b result=done",
        "zino: --datasets demo-media/photos/raw cannot be read. Everything else is served, and this too once it is there.",
        "zino: cannot listen on 192.168.7.20:8080: Address already in use",
        "zino: /srv/kim/diary is not usable",
        "zino: unknown option",
        "",
        "Usage: zino serve",
        "       zino support",
    ];
    journal((1_798_000_000_u64..).zip(lines).map(|(time, message)| {
        json!({
            "__REALTIME_TIMESTAMP": (time * 1_000_000).to_string(),
            "MESSAGE": message,
        })
    }))
}

pub(super) fn zed_history() -> Run {
    journal(
        [
            (1_794_900_000_u64, "scrub_start", "demo-media", 8),
            (1_794_919_000, "scrub_finish", "demo-media", 9),
            (1_797_460_001, "scrub_start", "demo-backup", 12),
            (1_797_480_000, "scrub_finish", "demo-backup", 13),
            (1_797_550_000, "scrub_start", "demo-media", 14),
            (1_797_553_600, "scrub_paused", "demo-media", 15),
            (1_797_557_200, "scrub_resume", "demo-media", 16),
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

pub(super) fn unit_history() -> Run {
    journal([json!({
        "__REALTIME_TIMESTAMP": "1797460000000000",
        "_UID": "0",
        "_PID": "1",
        "MESSAGE_ID": "39f53479d3a045ac8e11786248231fbf",
        "MESSAGE": "Started zfs-scrub@demo-backup.service - zpool scrub on demo-backup.",
        "UNIT": "zfs-scrub@demo-backup.service",
    })])
}
