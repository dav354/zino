//! Built-in synthetic inventory. Nothing here reads the host.

use std::collections::BTreeMap;

use crate::PoolSummary;
use crate::dataset::{Dataset, DatasetKind, DatasetProperties, Property, Source};
use crate::discovery::{Discovery, Observation, PoolFeatures, Sections, Vdev, Versions};
use crate::task::{Entry, Kind, Origin, State, Task};

const TIB: u64 = 1 << 40;
const GIB: u64 = 1 << 30;

pub(crate) fn snapshots(name: &str) -> crate::dataset::Snapshots {
    use std::time::{Duration, UNIX_EPOCH};
    if name == "demo-media/photos" {
        BTreeMap::from([(
            "demo-media/photos@daily".into(),
            UNIX_EPOCH + Duration::from_secs(1_797_552_000),
        )])
    } else {
        BTreeMap::new()
    }
}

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

fn prop<T>(value: T, source: Source) -> Property<T> {
    Property { value, source }
}

fn filesystem(guid: u64, used: u64, mounted: bool, mountpoint: Property<String>) -> Dataset {
    Dataset {
        guid,
        used_bytes: used,
        available_bytes: 7 * TIB,
        referenced_bytes: used,
        kind: DatasetKind::Filesystem {
            mounted,
            mountpoint,
        },
    }
}

fn properties(guid: u64, compression: Property<String>, quota: Option<u64>) -> DatasetProperties {
    DatasetProperties {
        guid,
        compression,
        quota_bytes: quota.map(|q| {
            prop(
                q,
                if q == 0 {
                    Source::Default
                } else {
                    Source::Local
                },
            )
        }),
        encryption: prop("off".into(), Source::Default),
        key_status: None,
    }
}

pub(crate) fn discovery() -> Discovery {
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
    let flags = |state: &str| BTreeMap::from([("feature@lz4_compress".into(), state.into())]);
    let features = BTreeMap::from([
        (
            1001,
            PoolFeatures {
                name: "demo-media".into(),
                compatibility: Some("off".into()),
                readonly: Some("off".into()),
                flags: flags("active"),
            },
        ),
        (
            1002,
            PoolFeatures {
                name: "demo-backup".into(),
                compatibility: Some("legacy".into()),
                readonly: Some("off".into()),
                flags: flags("disabled"),
            },
        ),
    ]);
    let inherited = |from: &str| Source::Inherited(from.into());
    let datasets = BTreeMap::from([
        (
            "demo-media".into(),
            filesystem(
                4001,
                5 * TIB,
                true,
                prop("/srv/media".into(), Source::Local),
            ),
        ),
        (
            "demo-media/photos".into(),
            filesystem(
                4002,
                2 * TIB,
                true,
                prop("/srv/media/photos".into(), inherited("demo-media")),
            ),
        ),
        (
            "demo-media/vm".into(),
            Dataset {
                guid: 4003,
                used_bytes: 64 * GIB,
                available_bytes: 7 * TIB,
                referenced_bytes: 20 * GIB,
                kind: DatasetKind::Volume {
                    size_bytes: prop(64 * GIB, Source::Local),
                },
            },
        ),
        (
            "demo-backup".into(),
            filesystem(4004, 6 * TIB, false, prop("none".into(), Source::Local)),
        ),
    ]);
    let property_set = BTreeMap::from([
        (
            "demo-media".into(),
            properties(4001, prop("lz4".into(), Source::Local), Some(0)),
        ),
        (
            "demo-media/photos".into(),
            properties(
                4002,
                prop("lz4".into(), inherited("demo-media")),
                Some(3 * TIB),
            ),
        ),
        (
            "demo-media/vm".into(),
            properties(4003, prop("lz4".into(), inherited("demo-media")), None),
        ),
        (
            "demo-backup".into(),
            properties(4004, prop("on".into(), Source::Default), Some(0)),
        ),
    ]);
    Discovery {
        observation: Observation::Demo,
        versions: Versions {
            userland: Ok("zfs-2.3.9".into()),
            module: Ok("zfs-kmod-2.3.9".into()),
        },
        pools: Ok(pools()),
        status: Ok(topology),
        features: Ok(features),
        datasets: Ok(datasets),
        properties: Ok(property_set),
        stale: Sections::default(),
    }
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

/// Synthetic host load in the shape of a live sample.
pub(crate) fn metrics() -> serde_json::Value {
    serde_json::json!({
        "observed_at": null,
        "arc": {"data": {"size_bytes": 12 * TIB / 1024, "target_bytes": 14 * TIB / 1024, "max_bytes": 16 * TIB / 1024}},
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
