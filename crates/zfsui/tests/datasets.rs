//! Dataset change previews and plans in `serve`, with a real helper socket and a fake root.

#[path = "datasets/apply.rs"]
mod apply;
#[path = "datasets/cli.rs"]
mod cli;
#[path = "datasets/clone.rs"]
mod clone;
mod common;
#[path = "datasets/compare.rs"]
mod compare;
#[path = "datasets/create.rs"]
mod create;
#[path = "datasets/dependencies.rs"]
mod dependencies;
#[path = "datasets/destructive.rs"]
mod destructive;
#[path = "datasets/keys.rs"]
mod keys;
#[path = "datasets/property.rs"]
mod property;
#[path = "datasets/restore.rs"]
mod restore;

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::json;

use common::helper::{Fake, granted, listing, media, set_source, settable, whole_tank};
use common::lab::Lab;
use common::router::{Pam, plan_id, post, reason, session, text};
use common::{Recorder, guest};
use zfsui::helper::{Grant, Grants, Listen};
use zfsui::host::{Query, Run};
use zfsui::pam::Account;
use zfsui::session::{IDLE, LIFETIME};
use zfsui::web::{App, router};

/// How the helper runs, if at all.
enum Helper {
    Absent,
    ReadOnly,
    Granting(Option<Grant>),
}

/// The unprivileged readings `serve` needs for a dataset change.
fn recorder() -> Recorder {
    let mut recorder = guest();
    let fake = Fake::inventory(&["idle"]);
    let readings = fake.readings.lock().unwrap();
    for query in [Query::Settable, Query::PoolFeatures] {
        recorder
            .replies
            .insert(query.clone(), readings[&query].clone());
    }
    for name in ["tank", "tank/media", "tank/media/photos", "tank/volume"] {
        recorder
            .replies
            .insert(Query::Snapshots(name.into()), listing(&[]));
        recorder
            .replies
            .insert(Query::SnapshotTree(name.into()), listing(&[]));
    }
    recorder
}

fn start(helper: Helper) -> Lab {
    let recorder = recorder();
    let root = Fake::inventory(&["idle"]);
    for (query, run) in &recorder.replies {
        if matches!(query, Query::Snapshots(_) | Query::SnapshotTree(_)) {
            root.set(query.clone(), run.clone());
        }
    }
    Lab::start(recorder, root, |listen| match helper {
        Helper::Absent => None,
        Helper::ReadOnly => Some(Listen {
            read_only: true,
            ..listen
        }),
        Helper::Granting(grant) => Some(Listen {
            grants: granted(grant.as_ref()),
            ..listen
        }),
    })
}

const SNAPSHOT_TREE: &str = "dataset=tank%2Fmedia&name=daily&recursive=on";

#[tokio::test]
async fn dataset_pages_explain_access_and_offer_forms_only_under_a_grant() {
    let absent = start(Helper::Absent);
    let cookie = session(&absent.router).await;
    let (status, page) = text(&absent.router, "/datasets/tank/media", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("sudo zfsui helper --datasets tank/media"));
    assert!(page.contains(r#"data-access="false""#));
    assert!(!page.contains("data-form="));

    for helper in [Helper::Granting(None), Helper::ReadOnly] {
        let lab = start(helper);
        let cookie = session(&lab.router).await;
        let (_, page) = text(&lab.router, "/datasets/tank/media", Some(&cookie)).await;
        assert!(!page.contains("data-form="), "{page}");
        assert!(
            page.contains("allows only scrub and TRIM") || page.contains("--read-only"),
            "{page}"
        );
    }

    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let photos = "/datasets/tank/media/photos";
    let (_, page) = text(&lab.router, photos, Some(&cookie)).await;
    assert!(page.contains(r#"data-access="true""#));
    assert!(page.contains(r#"href="/changes/create?dataset=tank/media/photos""#));
    let (_, page) = text(
        &lab.router,
        &format!("{photos}?tab=snapshots"),
        Some(&cookie),
    )
    .await;
    assert!(page.contains(r#"data-form="snapshot""#));
    let (_, page) = text(
        &lab.router,
        &format!("{photos}?tab=properties"),
        Some(&cookie),
    )
    .await;
    assert!(page.contains(r#"data-form="property""#));
    assert!(page.contains("Preview reset including descendants"));
    assert!(page.contains("<option>recordsize</option>"));
    let (_, parent) = text(&lab.router, "/datasets/tank", Some(&cookie)).await;
    assert!(parent.contains("allows changes only in tank/media and its descendants"));
    assert!(!parent.contains("data-form="));

    let tank = start(Helper::Granting(Some(whole_tank())));
    let cookie = session(&tank.router).await;
    let (_, volume) = text(
        &tank.router,
        "/datasets/tank/volume?tab=properties",
        Some(&cookie),
    )
    .await;
    assert!(volume.contains("<option>compression</option>"));
    assert!(volume.contains("<option>reservation</option>"));
    assert!(volume.contains("A volume cannot have children."));
    assert!(!volume.contains("/changes/create"));
    for missing in ["atime", "recordsize", "quota"] {
        assert!(!volume.contains(&format!("<option>{missing}</option>")));
    }
}

#[tokio::test]
async fn read_only_serve_offers_no_changes_and_says_why() {
    let recorder = Arc::new(recorder());
    let account = Account {
        uid: 1000,
        name: "alice".into(),
    };
    let app = App::with_timeouts(recorder.clone(), Pam, account, 8080, IDLE, LIFETIME);
    let router = router(app);
    let cookie = session(&router).await;
    let (_, page) = text(&router, "/datasets/tank/media", Some(&cookie)).await;
    assert!(!page.contains("data-form=") && !page.contains("/changes/"));
    // Every action stays visible with its reason.
    assert_eq!(page.matches(r#"data-available="false""#).count(), 5);
    assert!(page.contains("serve runs with --read-only."), "{page}");
    let (status, _) = text(&router, "/changes/create?dataset=tank", Some(&cookie)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (uri, body) in [
        ("/changes/snapshot", SNAPSHOT_TREE),
        ("/changes/create", "dataset=tank&name=films&preset=general"),
        (
            "/changes/property",
            "dataset=tank%2Fmedia&property=atime&action=set&value=off",
        ),
        ("/changes/apply", "plan=x"),
        ("/changes/key", "dataset=tank/media&action=load"),
    ] {
        let (status, _) = post(&router, uri, Some(&cookie), body, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    assert!(
        !recorder
            .calls()
            .iter()
            .any(|q| matches!(q, Query::Settable)),
        "read-only serve never plans"
    );
}

#[tokio::test]
async fn a_recursive_snapshot_is_previewed_and_applied_once_without_scripts() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let (status, page) = lab.post("/changes/snapshot", None, SNAPSHOT_TREE).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{page}");
    let foreign = post(
        &lab.router,
        "/changes/snapshot",
        Some(&cookie),
        SNAPSHOT_TREE,
        Some("http://evil.example"),
    )
    .await;
    assert_eq!(foreign.0, StatusCode::FORBIDDEN);

    let (status, page) = lab
        .post("/changes/snapshot", Some(&cookie), SNAPSHOT_TREE)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Review: snapshot tank/media@daily and descendants"));
    assert!(page.contains("<li>tank/media@daily</li>"));
    assert!(page.contains("<li>tank/media/photos@daily</li>"));
    assert!(page.contains("/usr/sbin/zfs snapshot -- tank/media@daily tank/media/photos@daily"));
    assert!(page.contains(r#"action="/changes/apply""#));
    assert!(page.contains(r#"href="/datasets/tank/media">Cancel</a>"#));
    assert!(lab.root.commands().is_empty(), "a preview runs nothing");

    let tree = Query::SnapshotTree("tank/media".into());
    lab.root.after(
        tree,
        listing(&["tank/media@daily", "tank/media/photos@daily"]),
    );
    let body = format!("plan={}", plan_id(&page));
    let (status, page) = lab.post("/changes/apply", Some(&cookie), &body).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Done: snapshot tank/media@daily and descendants"));
    assert!(page.contains("<li>tank/media@daily, created 2026-12-20T17:45:06Z</li>"));
    assert_eq!(
        lab.root.commands(),
        [[
            "snapshot",
            "--",
            "tank/media@daily",
            "tank/media/photos@daily"
        ]]
    );
    let (status, page) = lab.post("/changes/apply", Some(&cookie), &body).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(reason(&page), "plan_missing");
    // A maintenance apply cannot take a dataset plan either.
    let (status, _) = lab.post("/maintenance/apply", Some(&cookie), &body).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(lab.root.commands().len(), 1);
}

#[tokio::test]
async fn a_single_snapshot_of_a_volume_names_one_snapshot() {
    let lab = start(Helper::Granting(Some(whole_tank())));
    let cookie = session(&lab.router).await;
    let (status, page) = lab
        .post(
            "/changes/snapshot",
            Some(&cookie),
            "dataset=tank%2Fvolume&name=before%20upgrade",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(
        page.contains("/usr/sbin/zfs snapshot -- &#39;tank/volume@before upgrade&#39;"),
        "{page}"
    );
    lab.root.after(
        Query::Snapshots("tank/volume".into()),
        listing(&["tank/volume@before upgrade"]),
    );
    let (status, page) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}", plan_id(&page)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(
        lab.root.commands(),
        [["snapshot", "--", "tank/volume@before upgrade"]]
    );
}

#[tokio::test]
async fn invalid_or_taken_snapshots_get_no_plan() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    lab.recorder.replace(
        Query::SnapshotTree("tank/media".into()),
        listing(&["tank/media/photos@taken"]),
    );
    for (body, expected, text) in [
        (
            "dataset=tank%2Fmedia&name=-r",
            StatusCode::BAD_REQUEST,
            "does not start with -",
        ),
        (
            "dataset=tank%2Fmedia&name=a%2Fb",
            StatusCode::BAD_REQUEST,
            "letters, digits",
        ),
        (
            "dataset=tank%2Fmedia&name=a%40b",
            StatusCode::BAD_REQUEST,
            "letters, digits",
        ),
        (
            "dataset=tank%2Fmedia&name=d&recursive=yes",
            StatusCode::BAD_REQUEST,
            "Invalid form",
        ),
        (
            "dataset=tank%2Fmissing&name=d",
            StatusCode::NOT_FOUND,
            "not in the current reading",
        ),
        (
            "dataset=tank&name=d",
            StatusCode::SERVICE_UNAVAILABLE,
            "only in tank/media",
        ),
        (
            "dataset=tank%2Fmedia&name=taken&recursive=on",
            StatusCode::CONFLICT,
            "Already exists: tank/media/photos@taken",
        ),
    ] {
        let (status, page) = lab.post("/changes/snapshot", Some(&cookie), body).await;
        assert_eq!(status, expected, "{body}: {page}");
        assert!(page.contains(text), "{body}: {page}");
        assert!(!page.contains(r#"name="plan""#), "{body}");
    }
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_snapshot_plan_must_fit_one_helper_request() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    // Sixty long-named children do not.
    lab.recorder.edit(Query::DatasetList, |doc| {
        let template = doc["datasets"]["tank/media/photos"].clone();
        for i in 0..60 {
            let name = format!("tank/media/{i:0>40}");
            let mut child = template.clone();
            child["name"] = json!(name);
            child["properties"]["guid"]["value"] = json!((9000 + i).to_string());
            doc["datasets"][&name] = child;
        }
    });
    let (status, page) = lab
        .post("/changes/snapshot", Some(&cookie), SNAPSHOT_TREE)
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{page}");
    assert!(!page.contains(r#"name="plan""#));
    assert!(lab.root.commands().is_empty());
}
