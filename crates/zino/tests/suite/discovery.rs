//! Discovery runs against captured output only, never the developer's storage.

use crate::common::nas::documents::versions;
use crate::common::{self, change, fixture, guest, ok, probes};
use serde_json::{Value, json};
use zino_core::dataset::{DatasetKind, Property, Source};
use zino_core::discovery::discover;
use zino_core::query::{Query, Run};
use zino_core::redundancy::Redundancy;
use zino_core::zpool::ReadError;

const QUERIES: [Query; 5] = [
    Query::PoolList,
    Query::PoolStatus,
    Query::PoolFeatures,
    Query::DatasetList,
    Query::DatasetProperties,
];

#[tokio::test]
async fn every_probe_runs_once_and_features_belong_to_pool_guids() {
    let runner = guest();
    let observed = discover(&runner).await;
    assert_eq!(
        runner.calls(),
        [vec![Query::Version], QUERIES.to_vec()].concat()
    );
    assert_eq!(
        observed.versions.userland.as_deref(),
        Ok("zfs-2.3.9-0+deb13u1")
    );
    assert_eq!(
        observed.versions.module.as_deref(),
        Ok("zfs-kmod-2.3.9-0+deb13u1")
    );
    assert_eq!(observed.versions.mismatch(), Some(false));
    let pools = observed.pools.unwrap();
    let status = observed.status.unwrap().pools;
    let features = observed.features.unwrap();
    assert_eq!(features.len(), 2);
    for pool in pools {
        assert_eq!(status[&pool.name].guid, pool.guid);
        assert_eq!(features[&pool.guid].name, pool.name);
    }
    let tank = &features[&status["tank"].guid];
    let archive = &features[&status["archive"].guid];
    assert_eq!(tank.flags["feature@lz4_compress"], "active");
    assert_eq!(tank.flags["feature@large_blocks"], "enabled");
    assert_eq!(archive.flags["feature@lz4_compress"], "disabled");
    assert_eq!(archive.compatibility.as_deref(), Some("legacy"));
    assert_eq!(archive.readonly.as_deref(), Some("off"));
    let datasets = observed.datasets.unwrap();
    assert!(datasets.contains_key("tank/media/photos"));
    let properties = observed.properties.unwrap();
    assert_eq!(properties.len(), datasets.len());
    for (name, dataset) in datasets {
        assert_eq!(properties[&name].guid, dataset.guid);
    }
}

#[tokio::test]
async fn degraded_mirror_keeps_member_state_and_exact_pool_space() {
    let observed = discover(&guest()).await;
    let pools = observed.pools.unwrap();
    let pool = pools.iter().find(|p| p.name == "archive").unwrap();
    assert_eq!(pool.health, "DEGRADED");
    assert_eq!(
        (pool.size_bytes, pool.allocated_bytes, pool.free_bytes),
        (1006632960, 246784, 1006386176)
    );
    let status = observed.status.unwrap().pools;
    let root = &status["archive"];
    assert_eq!(root.guid, pool.guid);
    assert_eq!(root.state, pool.health);
    let mirror = &root.vdevs["mirror-0"];
    assert_eq!(mirror.vdev_type, "mirror");
    assert_eq!(mirror.state, "DEGRADED");
    assert_eq!(mirror.vdevs["vdc"].state, "ONLINE");
    assert_eq!(mirror.vdevs["vdd"].state, "FAULTED");
    assert_eq!(mirror.vdevs["vdd"].guid, 10208911032753683587);
}

#[tokio::test]
async fn invalid_members_do_not_erase_a_valid_listing() {
    let mut runner = guest();
    change(&mut runner, Query::PoolStatus, |doc| {
        let members =
            &mut doc["pools"]["archive"]["vdevs"]["archive"]["vdevs"]["mirror-0"]["vdevs"];
        members["vdd"]["guid"] = members["vdc"]["guid"].clone();
    });
    let observed = discover(&runner).await;
    let topology = observed.status.unwrap();
    assert_eq!(
        topology.errors,
        [("archive".into(), ReadError::InconsistentIdentity)].into()
    );
    assert_eq!(Vec::from_iter(topology.pools.keys()), ["tank"]);
    assert_eq!(observed.pools.unwrap().len(), 2);
    assert!(observed.datasets.is_ok());
}

#[tokio::test]
async fn filesystems_and_volumes_keep_distinct_units_mounts_and_sources() {
    let observed = discover(&guest()).await;
    let datasets = observed.datasets.unwrap();
    let media = &datasets["tank/media"];
    assert_eq!(
        (
            media.used_bytes,
            media.available_bytes,
            media.referenced_bytes
        ),
        (49152, 134168576, 24576)
    );
    assert!(matches!(
        media.kind,
        DatasetKind::Filesystem { mounted: true, .. }
    ));
    assert_eq!(
        datasets["tank/media/photos"].kind,
        DatasetKind::Filesystem {
            mounted: false,
            mountpoint: Property {
                value: "/mnt/media/photos".into(),
                source: Source::Inherited("tank/media".into())
            },
        }
    );
    assert_eq!(
        datasets["tank/volume"].kind,
        DatasetKind::Volume {
            size_bytes: Property {
                value: 32 * 1024 * 1024,
                source: Source::Local
            },
        }
    );
    let props = observed.properties.unwrap();
    assert_eq!(
        props["tank/media"].compression,
        Property {
            value: "lz4".into(),
            source: Source::Inherited("tank".into())
        }
    );
    assert_eq!(
        props["tank/media"].quota_bytes,
        Some(Property {
            value: 128 * 1024 * 1024,
            source: Source::Local
        })
    );
    assert_eq!(props["tank/volume"].quota_bytes, None);
    assert_eq!(
        props["tank"].quota_bytes,
        Some(Property {
            value: 0,
            source: Source::Default
        })
    );
    assert_eq!(props["tank/locked"].encryption.value, "aes-256-gcm");
    assert_eq!(
        props["tank/locked"].key_status.as_ref().unwrap().value,
        "unavailable"
    );
    assert!(matches!(
        datasets["tank/locked"].kind,
        DatasetKind::Filesystem { mounted: false, .. }
    ));
}

#[tokio::test]
async fn a_refresh_observes_external_changes_and_removals_without_write_back() {
    let mut runner = guest();
    let before = discover(&runner).await.properties.unwrap();
    assert_eq!(
        before["tank/media"].compression.source,
        Source::Inherited("tank".into())
    );
    change(&mut runner, Query::DatasetProperties, |doc| {
        doc["datasets"]["tank/media"]["properties"]["compression"] = json!({
            "value": "zstd", "source": {"type": "LOCAL", "data": "-"}
        });
    });
    for query in [Query::DatasetList, Query::DatasetProperties] {
        change(&mut runner, query, |doc| {
            doc["datasets"]
                .as_object_mut()
                .unwrap()
                .remove("tank/media/photos");
        });
    }
    let after = discover(&runner).await;
    let props = after.properties.unwrap();
    assert_eq!(
        props["tank/media"].compression,
        Property {
            value: "zstd".into(),
            source: Source::Local
        }
    );
    assert!(!props.contains_key("tank/media/photos"));
    assert!(!after.datasets.unwrap().contains_key("tank/media/photos"));
    assert_eq!(runner.calls().len(), 12);
}

#[tokio::test]
async fn invalid_dataset_values_do_not_turn_into_zero_or_unmounted() {
    for (name, field, value) in [
        ("tank", "used", "1K"),
        ("tank", "referenced", "18446744073709551616"),
        ("tank/media", "mounted", "-"),
        ("tank/volume", "volsize", "-"),
        ("tank/volume", "type", "filesystem"),
    ] {
        let mut runner = guest();
        change(&mut runner, Query::DatasetList, |doc| {
            doc["datasets"][name]["properties"][field]["value"] = json!(value);
        });
        let observed = discover(&runner).await;
        assert_eq!(observed.datasets, Err(ReadError::InvalidOutput), "{field}");
        assert!(observed.properties.is_ok());
    }
}

#[tokio::test]
async fn inheritance_requires_a_real_ancestor_not_just_a_prefix() {
    for parent in [
        json!("tank/med"),
        json!("tank/media"),
        json!("archive"),
        Value::Null,
    ] {
        let mut runner = guest();
        change(&mut runner, Query::DatasetProperties, |doc| {
            doc["datasets"]["tank/media"]["properties"]["compression"]["source"]["data"] = parent;
        });
        let observed = discover(&runner).await;
        assert!(observed.datasets.is_ok());
        assert_eq!(observed.properties, Err(ReadError::InvalidOutput));
    }
}

#[tokio::test]
async fn versions_can_differ_and_do_not_predict_cli_support() {
    let mut runner = guest();
    for (module, read, mismatch) in [
        ("zfs-kmod-2.3.9", Ok("zfs-kmod-2.3.9"), Some(false)),
        ("zfs-kmod-2.3.8", Ok("zfs-kmod-2.3.8"), Some(true)),
        (
            "zfs-kmod-not a version",
            Err(&ReadError::InvalidOutput),
            None,
        ),
        ("zfs-kmod-2.3.9\n", Err(&ReadError::InvalidOutput), None),
        ("2.3.9", Err(&ReadError::InvalidOutput), None),
    ] {
        runner
            .replies
            .insert(Query::Version, versions("zfs-2.3.9", module));
        let observed = discover(&runner).await;
        assert_eq!(observed.versions.userland.as_deref(), Ok("zfs-2.3.9"));
        assert_eq!(observed.versions.module.as_deref(), read);
        assert_eq!(observed.versions.mismatch(), mismatch);
        assert!(observed.properties.is_ok());
    }
    // Without the kernel module the command fails as a whole.
    let failed = Run::Error(ReadError::CommandFailed);
    runner.replies.insert(Query::Version, failed);
    let observed = discover(&runner).await;
    assert_eq!(observed.versions.userland, Err(ReadError::CommandFailed));
    assert!(observed.properties.is_ok());
}

#[tokio::test]
async fn optional_failures_are_local_and_never_retried() {
    let mut runner = guest();
    runner
        .replies
        .insert(Query::Version, Run::Error(ReadError::Unavailable));
    runner
        .replies
        .insert(Query::PoolFeatures, Run::Error(ReadError::Denied));
    runner.replies.insert(
        Query::DatasetProperties,
        Run::Error(ReadError::UnsupportedOption),
    );
    let observed = discover(&runner).await;
    assert_eq!(observed.versions.module, Err(ReadError::Unavailable));
    assert_eq!(observed.features, Err(ReadError::Denied));
    assert_eq!(observed.properties, Err(ReadError::UnsupportedOption));
    assert!(observed.datasets.is_ok());
    assert!(observed.status.is_ok());
    assert_eq!(observed.pools.unwrap().len(), 2);
    assert_eq!(runner.calls().len(), 6);
}

#[tokio::test]
async fn empty_host_keeps_versions_and_only_accepts_the_known_dataset_diagnostic() {
    let mut runner = guest();
    for (query, probe) in QUERIES
        .into_iter()
        .zip(probes()["empty"].as_array().unwrap())
    {
        runner.replies.insert(
            query,
            Run::Success {
                stdout: probe["stdout"].as_str().unwrap().as_bytes().to_vec(),
                stderr: probe["stderr"].as_str().unwrap().as_bytes().to_vec(),
            },
        );
    }
    let observed = discover(&runner).await;
    assert!(observed.versions.userland.is_ok());
    assert!(observed.pools.unwrap().is_empty());
    assert!(observed.status.unwrap().pools.is_empty());
    assert!(observed.features.unwrap().is_empty());
    assert!(observed.datasets.unwrap().is_empty());
    assert!(observed.properties.unwrap().is_empty());
    assert_eq!(runner.calls().len(), 6);
    let Run::Success { stderr, .. } = runner.replies.get_mut(&Query::DatasetList).unwrap() else {
        panic!()
    };
    *stderr = b"unexpected warning".to_vec();
    assert_eq!(
        discover(&runner).await.datasets,
        Err(ReadError::InvalidOutput)
    );
}

#[tokio::test]
async fn unfamiliar_feature_evidence_is_preserved_but_user_properties_are_not() {
    let mut runner = guest();
    change(&mut runner, Query::PoolFeatures, |doc| {
        let props = doc["pools"]["tank"]["properties"].as_object_mut().unwrap();
        props.remove("readonly");
        props.remove("feature@encryption");
        props.insert("feature@future".into(), json!({"value":"new-state"}));
        props.insert("unsupported@org:future".into(), json!({"value":"readonly"}));
        props.insert("org:private".into(), json!({"value":"not for display"}));
    });
    let observed = discover(&runner).await;
    let features = observed.features.unwrap();
    let tank = &features[&observed.status.unwrap().pools["tank"].guid];
    assert_eq!(tank.readonly, None);
    assert!(!tank.flags.contains_key("feature@encryption"));
    assert_eq!(tank.flags["feature@future"], "new-state");
    assert_eq!(tank.flags["unsupported@org:future"], "readonly");
    assert!(!tank.flags.contains_key("org:private"));
}

#[tokio::test]
async fn malformed_or_unsupported_documents_are_not_empty_observations() {
    let mut runner = guest();
    change(&mut runner, Query::PoolStatus, |doc| {
        doc["output_version"]["command"] = json!("zpool list")
    });
    change(&mut runner, Query::PoolFeatures, |doc| {
        doc["output_version"]["vers_major"] = json!(99)
    });
    runner
        .replies
        .insert(Query::DatasetList, ok(b"{\"datasets\":"));
    change(&mut runner, Query::DatasetProperties, |doc| {
        doc["datasets"] = json!([])
    });
    let observed = discover(&runner).await;
    assert_eq!(observed.pools.unwrap().len(), 2);
    assert_eq!(observed.status, Err(ReadError::InvalidOutput));
    assert_eq!(observed.features, Err(ReadError::UnsupportedVersion));
    assert_eq!(observed.datasets, Err(ReadError::InvalidOutput));
    assert_eq!(observed.properties, Err(ReadError::InvalidOutput));
}

#[tokio::test]
async fn reused_names_cannot_join_different_resources() {
    let mut runner = guest();
    change(&mut runner, Query::PoolStatus, |doc| {
        doc["pools"]["tank"]["pool_guid"] = json!("42")
    });
    change(&mut runner, Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["pool_guid"] = json!("42");
        doc["pools"]["tank"]["properties"]["guid"]["value"] = json!("42");
    });
    change(&mut runner, Query::DatasetProperties, |doc| {
        doc["datasets"]["tank/media"]["properties"]["guid"]["value"] = json!("42");
    });
    let observed = discover(&runner).await;
    assert!(observed.pools.is_ok());
    assert!(observed.datasets.is_ok());
    let topology = observed.status.unwrap();
    assert_eq!(
        topology.errors,
        [("tank".into(), ReadError::InconsistentIdentity)].into()
    );
    assert_eq!(Vec::from_iter(topology.pools.keys()), ["archive"]);
    assert_eq!(observed.features, Err(ReadError::InconsistentIdentity));
    assert_eq!(observed.properties, Err(ReadError::InconsistentIdentity));
}

#[tokio::test]
async fn a_pool_in_only_one_reading_is_an_error_for_that_pool() {
    for query in [Query::PoolList, Query::PoolStatus] {
        let mut runner = guest();
        change(&mut runner, query, |doc| {
            doc["pools"].as_object_mut().unwrap().remove("archive");
        });
        let topology = discover(&runner).await.status.unwrap();
        assert_eq!(
            topology.errors,
            [("archive".into(), ReadError::InconsistentIdentity)].into()
        );
        assert_eq!(Vec::from_iter(topology.pools.keys()), ["tank"]);
    }
}

#[tokio::test]
async fn an_online_pool_with_a_degraded_root_is_never_accepted() {
    let mut runner = guest();
    change(&mut runner, Query::PoolStatus, |doc| {
        doc["pools"]["archive"]["state"] = json!("ONLINE")
    });
    let topology = discover(&runner).await.status.unwrap();
    assert_eq!(
        topology.errors,
        [("archive".into(), ReadError::InvalidOutput)].into()
    );
}

fn with_device_classes() -> common::Recorder {
    let mut runner = guest();
    let status = fixture("proxmox-9.3/openzfs-2.4.4/device-classes-status.json");
    runner.replies.insert(Query::PoolStatus, ok(&status));
    runner
        .replies
        .insert(Query::PoolList, Run::Error(ReadError::Unavailable));
    runner
}

#[tokio::test]
async fn devices_beside_the_data_keep_their_class() {
    let topology = discover(&with_device_classes()).await.status.unwrap();
    let root = &topology.pools["classes"];
    for (name, class) in [
        ("mirror-0", "normal"),
        ("mirror-1", "normal"),
        ("mirror-2", "special"),
        ("mirror-3", "log"),
        ("/var/tmp/classes/dd", "dedup"),
        ("/var/tmp/classes/cache", "l2cache"),
        ("/var/tmp/classes/spare", "spare"),
    ] {
        assert_eq!(root.vdevs[name].class, class, "{name}");
    }
    let log = &root.vdevs["mirror-3"].vdevs["/var/tmp/classes/l1"];
    assert_eq!(log.path.as_deref(), Some("/var/tmp/classes/l1"));
    assert_eq!(log.checksum_errors.as_deref(), Some("0"));
    let spare = &root.vdevs["/var/tmp/classes/spare"];
    assert_eq!((spare.state.as_str(), &spare.read_errors), ("AVAIL", &None));
}

#[tokio::test]
async fn a_spare_may_repeat_a_device_but_a_cache_may_not() {
    let repeat = |section: &'static str| {
        let mut runner = with_device_classes();
        change(&mut runner, Query::PoolStatus, |doc| {
            let pool = &mut doc["pools"]["classes"];
            let data = "/var/tmp/classes/a";
            let used = pool["vdevs"]["classes"]["vdevs"]["mirror-0"]["vdevs"][data].clone();
            pool[section] = json!({ data: used });
        });
        async move { discover(&runner).await.status.unwrap() }
    };
    // A spare in use is listed among the data as well.
    assert!(repeat("spares").await.errors.is_empty());
    assert_eq!(
        repeat("l2cache").await.errors["classes"],
        ReadError::InconsistentIdentity
    );
}

#[tokio::test]
async fn a_spare_in_use_appears_in_both_places() {
    let mut runner = with_device_classes();
    let status = fixture("proxmox-9.3/openzfs-2.4.4/spare-in-use-status.json");
    runner.replies.insert(Query::PoolStatus, ok(&status));
    let topology = discover(&runner).await.status.unwrap();
    let root = &topology.pools["classes"];
    assert_eq!(root.vdevs["/var/tmp/classes/f"].state, "INUSE");
    let replaced = &root.vdevs["mirror-0"].vdevs["spare-0"];
    assert_eq!(replaced.vdevs["/var/tmp/classes/f"].state, "ONLINE");
}

#[tokio::test]
async fn a_running_resilver_takes_its_disks_out_of_the_count() {
    let left = async |edit: &dyn Fn(&mut Value)| {
        let mut runner = with_device_classes();
        let status = fixture("proxmox-9.3/openzfs-2.4.4/spare-in-use-status.json");
        let mut doc: Value = serde_json::from_slice(&status).unwrap();
        edit(&mut doc["pools"]["classes"]);
        let status = serde_json::to_vec(&doc).unwrap();
        runner.replies.insert(Query::PoolStatus, ok(&status));
        let topology = discover(&runner).await.status.unwrap();
        Redundancy::of_pool(&topology.pools["classes"]).map(|found| found.left)
    };
    let mark = |pool: &mut Value, field: &str| {
        let mirror = &mut pool["vdevs"]["classes"]["vdevs"]["mirror-0"]["vdevs"];
        mirror["/var/tmp/classes/b"][field] = "4096".into();
    };
    assert_eq!(left(&|_| {}).await, Some(1));
    // The number stays after the end.
    assert_eq!(left(&|pool| mark(pool, "scan_processed")).await, Some(1));
    let running = |pool: &mut Value| pool["scan_stats"]["state"] = "SCANNING".into();
    assert_eq!(left(&running).await, None);
    let written = |pool: &mut Value| {
        running(pool);
        mark(pool, "scan_processed");
    };
    // The spare group still fills its place twice.
    assert_eq!(left(&written).await, Some(1));
    let first = |pool: &mut Value| {
        written(pool);
        let mirror = &mut pool["vdevs"]["classes"]["vdevs"]["mirror-0"]["vdevs"];
        mirror["spare-0"]["vdevs"]["/var/tmp/classes/f"]["scan_processed"] = "4096".into();
    };
    assert_eq!(left(&first).await, Some(0));
    let scrub = |pool: &mut Value| {
        first(pool);
        pool["scan_stats"]["function"] = "SCRUB".into();
    };
    assert_eq!(left(&scrub).await, Some(1), "a scrub that repairs");
    let deferred = |pool: &mut Value| mark(pool, "resilver_deferred");
    assert_eq!(left(&deferred).await, Some(1));
    let rebuild = |state: &'static str| {
        move |pool: &mut Value| {
            pool["scan_stats"]["rebuild_stats"] = json!({"mirror-0": {"state": state}});
        }
    };
    assert_eq!(left(&rebuild("ACTIVE")).await, None);
    assert_eq!(left(&rebuild("COMPLETE")).await, Some(1));
}
