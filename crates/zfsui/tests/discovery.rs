//! Discovery runs against captured output only, never the developer's storage.
mod common;

use common::{Recorder, ok, probes};
use serde_json::{Value, json};
use zfsui::discovery::discover;
use zfsui::host::{Query, Run};
use zfsui::zpool::ReadError;

const QUERIES: [Query; 5] = [
    Query::PoolList,
    Query::PoolStatus,
    Query::PoolFeatures,
    Query::DatasetList,
    Query::DatasetProperties,
];

fn guest() -> Recorder {
    let mut runner = Recorder::new(
        ok(include_bytes!(
            "../../../tests/fixtures/debian-13/openzfs-2.3.9/inventory-list.json"
        )),
        ok(include_bytes!(
            "../../../tests/fixtures/debian-13/openzfs-2.3.9/inventory-status.json"
        )),
    );
    runner.replies.extend([
        (
            Query::Version,
            ok(probes()["baseline"][1]["stdout"]
                .as_str()
                .unwrap()
                .as_bytes()),
        ),
        (
            Query::PoolFeatures,
            ok(include_bytes!(
                "../../../tests/fixtures/debian-13/openzfs-2.3.9/inventory-features.json"
            )),
        ),
        (
            Query::DatasetList,
            ok(include_bytes!(
                "../../../tests/fixtures/debian-13/openzfs-2.3.9/inventory-datasets.json"
            )),
        ),
        (
            Query::DatasetProperties,
            ok(include_bytes!(
                "../../../tests/fixtures/debian-13/openzfs-2.3.9/inventory-properties.json"
            )),
        ),
    ]);
    runner
}

fn change(runner: &mut Recorder, query: Query, edit: impl FnOnce(&mut Value)) {
    let Run::Success { stdout, .. } = runner.replies.get_mut(&query).unwrap() else {
        panic!()
    };
    let mut doc = serde_json::from_slice(stdout).unwrap();
    edit(&mut doc);
    *stdout = serde_json::to_vec(&doc).unwrap();
}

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
    let status = observed.status.unwrap();
    let features = observed.features.unwrap();
    assert_eq!(features.len(), 2);
    for pool in pools {
        assert_eq!(status[&pool.name], pool.guid);
        assert_eq!(features[&pool.guid].name, pool.name);
    }
    let tank = &features[&status["tank"]];
    let archive = &features[&status["archive"]];
    assert_eq!(tank.flags["feature@lz4_compress"], "active");
    assert_eq!(tank.flags["feature@large_blocks"], "enabled");
    assert_eq!(archive.flags["feature@lz4_compress"], "disabled");
    assert_eq!(archive.compatibility.as_deref(), Some("legacy"));
    assert_eq!(archive.readonly.as_deref(), Some("off"));
    let datasets = observed.datasets.unwrap();
    assert!(datasets.contains_key("tank/media/photos"));
    assert_eq!(observed.properties.unwrap(), datasets);
}

#[tokio::test]
async fn versions_are_independent_and_do_not_predict_cli_support() {
    let mut runner = guest();
    for (output, module, mismatch) in [
        (
            "zfs-2.3.9\nzfs-kmod-2.3.8\n",
            Ok("zfs-kmod-2.3.8"),
            Some(true),
        ),
        ("zfs-2.3.9\n", Err(&ReadError::Unavailable), None),
        (
            "zfs-2.3.9\nzfs-kmod-not a version\n",
            Err(&ReadError::InvalidOutput),
            None,
        ),
        (
            "zfs-2.3.9\nzfs-kmod-1\nzfs-kmod-2\n",
            Err(&ReadError::InvalidOutput),
            None,
        ),
    ] {
        runner.replies.insert(Query::Version, ok(output.as_bytes()));
        let observed = discover(&runner).await;
        assert_eq!(observed.versions.userland.as_deref(), Ok("zfs-2.3.9"));
        assert_eq!(observed.versions.module.as_deref(), module);
        assert_eq!(observed.versions.mismatch(), mismatch);
        assert!(observed.properties.is_ok());
    }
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
    assert!(observed.status.unwrap().is_empty());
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
    let tank = &features[&observed.status.unwrap()["tank"]];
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
    assert_eq!(observed.status, Err(ReadError::InconsistentIdentity));
    assert_eq!(observed.features, Err(ReadError::InconsistentIdentity));
    assert_eq!(observed.properties, Err(ReadError::InconsistentIdentity));
}
