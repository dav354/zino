//! Changes of the dataset that the host runs from get a plain warning and are never refused.

use axum::http::StatusCode;
use serde_json::json;

use crate::common::guest;
use crate::common::helper::{Fake, granted, listing, whole_tank};
use crate::common::lab::Lab;
use crate::common::router::{plan_id, session};
use zino_core::query::Query;
use zino_helper::Listen;

const WARNING: &str = "This host runs from tank/media.";

/// A host whose `/` is `tank/media`.
fn lab() -> Lab {
    let mut recorder = guest();
    let root = Fake::inventory(&["idle"]);
    for query in [Query::Settable, Query::PoolFeatures] {
        let reading = root.reading(&query);
        recorder.replies.insert(query, reading);
    }
    for name in ["tank/media", "tank/media/photos"] {
        for query in [
            Query::Snapshots(name.into()),
            Query::SnapshotTree(name.into()),
        ] {
            recorder.replies.insert(query.clone(), listing(&[]));
            root.set(query, listing(&[]));
        }
    }
    let lab = Lab::start(recorder, root, |listen| {
        Some(Listen {
            grants: granted(Some(&whole_tank())),
            ..listen
        })
    });
    lab.edit(Query::DatasetList, |doc| {
        doc["datasets"]["tank/media"]["properties"]["mountpoint"]["value"] = json!("/");
    });
    lab
}

#[tokio::test]
async fn a_change_of_the_running_system_is_reviewed_with_a_warning() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let property = |dataset: &str| {
        let dataset = dataset.replace('/', "%2F");
        format!("dataset={dataset}&property=atime&action=set&value=off")
    };
    for (dataset, warned) in [
        ("tank/media", true),
        ("tank", true),
        ("tank/media/photos", true),
        ("tank/locked", false),
    ] {
        let form = property(dataset);
        let (status, page) = lab.post("/changes/property", Some(&cookie), &form).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page.contains(WARNING), warned, "{dataset}");
    }
    // It adds to a warning about something else.
    let form = "dataset=tank%2Fmedia&property=sync&action=set&value=disabled";
    let (_, page) = lab.post("/changes/property", Some(&cookie), form).await;
    assert!(page.contains(WARNING) && page.contains("With sync=disabled"));
    // A snapshot takes nothing away.
    let form = "dataset=tank%2Fmedia&name=daily";
    let (status, page) = lab.post("/changes/snapshot", Some(&cookie), form).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!page.contains(WARNING));
}

#[tokio::test]
async fn the_warning_refuses_nothing() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let form = "dataset=tank%2Fmedia&property=atime&action=set&value=off";
    let (_, page) = lab.post("/changes/property", Some(&cookie), form).await;
    let plan = format!("plan={}", plan_id(&page));
    lab.post("/changes/apply", Some(&cookie), &plan).await;
    assert_eq!(
        lab.root.commands(),
        [["set", "--", "atime=off", "tank/media"]]
    );
}
