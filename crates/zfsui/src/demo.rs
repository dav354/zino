//! Built-in synthetic inventory. Nothing here reads the host.

pub(crate) mod storage;

use std::collections::BTreeMap;

use crate::PoolSummary;
use crate::dataset;
use crate::discovery::{Discovery, Observation, PoolFeatures, Sections, Vdev, Versions};
use crate::host::Query;
use crate::metrics::{History, Range};
use crate::task::{Entry, Kind, Origin, State, Task};
use storage::Storage;

const TIB: u64 = 1 << 40;
const GIB: u64 = 1 << 30;

pub(crate) fn pools() -> Vec<PoolSummary> {
    vec![
        PoolSummary {
            name: "demo-media".into(),
            guid: 1001,
            health: "ONLINE".into(),
            size_bytes: 12 * TIB,
            allocated_bytes: 5 * TIB,
            free_bytes: 7 * TIB,
        },
        PoolSummary {
            name: "demo-backup".into(),
            guid: 1002,
            health: "DEGRADED".into(),
            size_bytes: 8 * TIB,
            allocated_bytes: 6 * TIB,
            free_bytes: 2 * TIB,
        },
    ]
}

fn vdev(name: &str, guid: u64, kind: &str, state: &str, children: Vec<Vdev>) -> Vdev {
    Vdev {
        name: name.into(),
        guid,
        vdev_type: kind.into(),
        state: state.into(),
        vdevs: children.into_iter().map(|v| (v.name.clone(), v)).collect(),
    }
}

fn mirror(name: &str, guid: u64, state: &str, disks: [(&str, u64, &str); 2]) -> Vdev {
    let disks = disks.map(|(n, g, s)| vdev(n, g, "disk", s, Vec::new()));
    vdev(name, guid, "mirror", state, disks.into())
}

/// The fixed pools with the current synthetic datasets.
pub(crate) fn discovery(storage: &Storage) -> Discovery {
    let topology = BTreeMap::from([
        (
            "demo-media".into(),
            vdev(
                "demo-media",
                1001,
                "root",
                "ONLINE",
                vec![
                    mirror(
                        "mirror-0",
                        2001,
                        "ONLINE",
                        [("sda", 3001, "ONLINE"), ("sdb", 3002, "ONLINE")],
                    ),
                    mirror(
                        "mirror-1",
                        2002,
                        "ONLINE",
                        [("sdc", 3003, "ONLINE"), ("sdd", 3004, "ONLINE")],
                    ),
                ],
            ),
        ),
        (
            "demo-backup".into(),
            vdev(
                "demo-backup",
                1002,
                "root",
                "DEGRADED",
                vec![mirror(
                    "mirror-0",
                    2003,
                    "DEGRADED",
                    [("sde", 3005, "ONLINE"), ("sdf", 3006, "FAULTED")],
                )],
            ),
        ),
    ]);
    let datasets = dataset::list(storage.read(&Query::DatasetList).capture());
    let properties = dataset::properties(
        storage.read(&Query::DatasetProperties).capture(),
        datasets.as_ref().ok(),
    );
    Discovery {
        observation: Observation::Demo,
        versions: Versions {
            userland: Ok("zfs-2.3.9".into()),
            module: Ok("zfs-kmod-2.3.9".into()),
        },
        pools: Ok(pools()),
        status: Ok(topology),
        features: Ok(features()),
        datasets,
        properties,
        stale: Sections::default(),
    }
}

/// Feature flags by pool GUID; the backup pool keeps an old compatibility set.
fn features() -> BTreeMap<u64, PoolFeatures> {
    let flags = |state: &str| {
        [
            "feature@encryption",
            "feature@large_blocks",
            "feature@lz4_compress",
            "feature@zstd_compress",
        ]
        .into_iter()
        .map(|flag| (flag.to_owned(), state.to_owned()))
        .collect()
    };
    let pool = |name: &str, compatibility: &str, state: &str| PoolFeatures {
        name: name.into(),
        compatibility: Some(compatibility.into()),
        readonly: Some("off".into()),
        flags: flags(state),
    };
    BTreeMap::from([
        (1001, pool("demo-media", "off", "active")),
        (1002, pool("demo-backup", "legacy", "disabled")),
    ])
}

/// A running external scrub and a finished timer scrub, at fixed synthetic times.
pub(crate) fn tasks() -> Vec<Task> {
    let scrub = |pool: &str, guid: u64, started: u64| Task {
        id: format!("scrub-{guid}-{started}"),
        kind: Kind::Scrub,
        pool: pool.into(),
        pool_guid: guid,
        state: State::Running,
        origin: Origin::External,
        actor: None,
        started_at: Some(started),
        paused_at: None,
        ended_at: None,
        done_bytes: 0,
        total_bytes: 0,
        errors: Some(0),
        rate_bytes_per_second: None,
        eta_seconds: None,
        stale: false,
    };
    vec![
        Task {
            done_bytes: 3 * TIB + 200 * GIB,
            total_bytes: 5 * TIB,
            rate_bytes_per_second: Some(GIB / 4),
            eta_seconds: Some(7_372),
            ..scrub("demo-media", 1001, 1_797_550_000)
        },
        Task {
            state: State::Completed,
            origin: Origin::Unit("zfs-scrub@demo-backup.service".into()),
            ended_at: Some(1_797_480_000),
            done_bytes: 6 * TIB,
            total_bytes: 6 * TIB,
            ..scrub("demo-backup", 1002, 1_797_460_000)
        },
    ]
}

/// Synthetic journal lines matching [`tasks`].
pub(crate) fn history() -> Vec<Entry> {
    let zed = |time: u64, class: &str, pool: &str, eid: u32| Entry {
        time: time * 1_000_000,
        source: "zed",
        message: format!("eid={eid} class={class} pool='{pool}'"),
        unit: None,
        class: Some(class.into()),
        pool: Some(pool.into()),
    };
    vec![
        Entry {
            time: 1_797_460_000 * 1_000_000,
            source: "systemd",
            message: "Started zfs-scrub@demo-backup.service - zpool scrub on demo-backup.".into(),
            unit: Some("zfs-scrub@demo-backup.service".into()),
            class: None,
            pool: None,
        },
        zed(1_797_460_001, "scrub_start", "demo-backup", 12),
        zed(1_797_480_000, "scrub_finish", "demo-backup", 13),
        zed(1_797_550_000, "scrub_start", "demo-media", 14),
    ]
}

/// Smooth synthetic curves for every range, oldest first.
pub(crate) fn metric_history(now: u64) -> History {
    let mut history = History::default();
    let gib = (TIB / 1024) as f64;
    let mib = f64::from(1 << 20);
    for range in Range::ALL.into_iter().rev() {
        for back in (0..120).rev() {
            let at = now.saturating_sub(back * range.step());
            let wave = |period: f64| ((at as f64 / period).sin() + 1.0) / 2.0;
            history.record(
                at,
                [
                    ("cpu".into(), 8.0 + 16.0 * wave(500.0) * wave(170.0)),
                    ("arc".into(), (11.0 + wave(9000.0)) * gib),
                    ("other".into(), (5.0 + wave(4000.0)) * gib),
                    ("disk_read".into(), (180.0 + 240.0 * wave(900.0)) * mib),
                    ("disk_write".into(), 60.0 * wave(400.0) * mib),
                    ("net_receive".into(), 48.0 * wave(700.0) * mib),
                    ("net_send".into(), 12.0 * wave(300.0) * mib),
                ],
            );
        }
    }
    history
}

/// Synthetic host load in the shape of a live sample.
pub(crate) fn metrics() -> serde_json::Value {
    serde_json::json!({
        "observed_at": null,
        "arc": {"data": {"size_bytes": 12 * TIB / 1024, "target_bytes": 14 * TIB / 1024, "max_bytes": 16 * TIB / 1024, "hit_percent": 97.4}},
        "memory": {"data": {"total_bytes": 32 * TIB / 1024, "available_bytes": 14 * TIB / 1024}},
        "now": {"cpu": 23.5, "arc": 12 * TIB / 1024, "other": 6 * TIB / 1024, "disk_read": 418 << 20, "disk_write": 0, "net_receive": 48 << 20, "net_send": 3 << 20},
        "cpu": {"data": {"busy_percent": 23.5}},
        "pressure": {
            "cpu": {"data": {"some_avg10_percent": 0.4}},
            "memory": {"data": {"some_avg10_percent": 0.0, "full_avg10_percent": 0.0}},
            "io": {"data": {"some_avg10_percent": 6.2, "full_avg10_percent": 5.8}},
        },
        "network": {"data": [
            {"name": "demo0", "rx_bytes_per_second": 48 << 20, "tx_bytes_per_second": 3 << 20},
        ]},
        "disks": {"data": [
            {"name": "sda", "zvol": false, "read_bytes_per_second": 210 << 20, "write_bytes_per_second": 0},
            {"name": "sdb", "zvol": false, "read_bytes_per_second": 208 << 20, "write_bytes_per_second": 0},
            {"name": "zd0", "zvol": true, "read_bytes_per_second": null, "write_bytes_per_second": null},
        ]},
    })
}
