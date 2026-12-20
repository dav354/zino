//! Dataset change previews and plans in `serve`, with a real helper socket and a fake root.

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::json;
use tower::ServiceExt;

use common::helper::{Fake, Scratch, listing, own_uid, settable};
use common::router::{HOST, Pam, session, text};
use common::{Recorder, guest};
use zfsui::helper::{self, Grant, Listen};
use zfsui::host::{Query, Run};
use zfsui::pam::Account;
use zfsui::session::{IDLE, LIFETIME};
use zfsui::web::{App, router};

fn media() -> Grant {
    Grant {
        name: "tank/media".into(),
        pool_guid: "6087070891990499838".into(),
        guid: "11342623268545973122".into(),
    }
}

fn whole_tank() -> Grant {
    Grant {
        name: "tank".into(),
        pool_guid: "6087070891990499838".into(),
        guid: "802567820450114399".into(),
    }
}

/// How the helper runs, if at all.
enum Helper {
    Absent,
    ReadOnly,
    Granting(Option<Grant>),
}

/// `serve` with the Debian inventory and a helper whose root sees the same.
struct Lab {
    router: Router,
    recorder: Arc<Recorder>,
    root: Arc<Fake>,
    _scratch: Scratch,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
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

impl Lab {
    async fn new(helper: Helper) -> Self {
        let recorder = Arc::new(recorder());
        let account = Account {
            uid: 1000,
            name: "alice".into(),
        };
        let app = App::with_timeouts(recorder.clone(), Pam, account, 8080, IDLE, LIFETIME);
        let scratch = Scratch::new();
        let root = Arc::new(Fake::inventory(&["idle"]));
        for (query, run) in &recorder.replies {
            if matches!(query, Query::Snapshots(_) | Query::SnapshotTree(_)) {
                root.set(query.clone(), run.clone());
            }
        }
        let mut stop = None;
        let listen = match helper {
            Helper::Absent => None,
            Helper::ReadOnly => Some(Listen {
                read_only: true,
                ..scratch.listen(own_uid())
            }),
            Helper::Granting(grant) => Some(Listen {
                datasets: grant,
                ..scratch.listen(own_uid())
            }),
        };
        match listen {
            Some(listen) => {
                app.enable_writes(listen.socket.clone());
                stop = Some(spawn(&root, listen));
            }
            None => app.enable_writes(scratch.0.join("absent.sock")),
        }
        Self {
            router: router(app),
            recorder,
            root,
            _scratch: scratch,
            stop,
        }
    }

    async fn post(&self, uri: &str, cookie: Option<&str>, body: &str) -> (StatusCode, String) {
        post(&self.router, uri, cookie, body, None).await
    }

    /// Stop the helper and start it again on the same socket with another grant.
    async fn restart(&mut self, listen: impl FnOnce(Listen) -> Listen) {
        let _ = self.stop.take().unwrap().send(());
        let listen = listen(self._scratch.listen(own_uid()));
        for _ in 0..100 {
            if !listen.socket.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.stop = Some(spawn(&self.root, listen));
    }

    /// Change what both `serve` and the helper's root read from now on.
    fn edit(&self, query: Query, edit: impl Fn(&mut serde_json::Value)) {
        self.recorder.edit(query.clone(), &edit);
        self.root.edit(query, &edit);
    }
}

fn spawn(root: &Arc<Fake>, listen: Listen) -> tokio::sync::oneshot::Sender<()> {
    let listener = helper::bind(&listen).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let serving = root.clone();
    tokio::spawn(async move {
        helper::serve(
            &*serving,
            &listen,
            listener,
            async {
                let _ = rx.await;
            },
            |_| {},
        )
        .await;
    });
    tx
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

async fn post(
    router: &Router,
    uri: &str,
    cookie: Option<&str>,
    body: &str,
    origin: Option<&str>,
) -> (StatusCode, String) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    if let Some(origin) = origin {
        builder = builder.header(header::ORIGIN, origin);
    }
    let reply = router
        .clone()
        .oneshot(builder.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap();
    let status = reply.status();
    let bytes = reply.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

fn plan_id(page: &str) -> String {
    let start = page.find(r#"name="plan" value=""#).expect("a plan form") + 19;
    page[start..start + 64].to_owned()
}

fn set_source(
    doc: &mut serde_json::Value,
    dataset: &str,
    key: &str,
    value: &str,
    source: &str,
    data: &str,
) {
    doc["datasets"][dataset]["properties"][key] =
        json!({"value": value, "source": {"type": source, "data": data}});
}

const SNAPSHOT_TREE: &str = "dataset=tank%2Fmedia&name=daily&recursive=on";

#[tokio::test]
async fn dataset_pages_explain_access_and_offer_forms_only_under_a_grant() {
    let absent = Lab::new(Helper::Absent).await;
    let cookie = session(&absent.router).await;
    let (status, page) = text(&absent.router, "/datasets/tank/media", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("sudo zfsui helper --datasets tank/media"));
    assert!(page.contains(r#"data-access="false""#));
    assert!(!page.contains("data-form="));

    for helper in [Helper::Granting(None), Helper::ReadOnly] {
        let lab = Lab::new(helper).await;
        let cookie = session(&lab.router).await;
        let (_, page) = text(&lab.router, "/datasets/tank/media", Some(&cookie)).await;
        assert!(!page.contains("data-form="), "{page}");
        assert!(
            page.contains("allows only scrub and TRIM") || page.contains("--read-only"),
            "{page}"
        );
    }

    let lab = Lab::new(Helper::Granting(Some(media()))).await;
    let cookie = session(&lab.router).await;
    let (_, page) = text(&lab.router, "/datasets/tank/media/photos", Some(&cookie)).await;
    assert!(page.contains(r#"data-access="true""#));
    assert!(page.contains(r#"data-form="snapshot""#));
    assert!(page.contains(r#"data-form="property""#));
    assert!(page.contains("<option>recordsize</option>"));
    let (_, parent) = text(&lab.router, "/datasets/tank", Some(&cookie)).await;
    assert!(parent.contains("allows changes only in tank/media and its descendants"));
    assert!(!parent.contains("data-form="));

    let tank = Lab::new(Helper::Granting(Some(whole_tank()))).await;
    let cookie = session(&tank.router).await;
    let (_, volume) = text(&tank.router, "/datasets/tank/volume", Some(&cookie)).await;
    assert!(volume.contains("<option>compression</option>"));
    assert!(volume.contains("<option>reservation</option>"));
    for missing in ["atime", "recordsize", "quota"] {
        assert!(!volume.contains(&format!("<option>{missing}</option>")));
    }
}

#[tokio::test]
async fn read_only_serve_and_the_demo_offer_no_changes() {
    let recorder = Arc::new(recorder());
    let account = Account {
        uid: 1000,
        name: "alice".into(),
    };
    let app = App::with_timeouts(recorder.clone(), Pam, account, 8080, IDLE, LIFETIME);
    let router = router(app);
    let cookie = session(&router).await;
    let (_, page) = text(&router, "/datasets/tank/media", Some(&cookie)).await;
    assert!(!page.contains("<h2>Changes</h2>") && !page.contains("data-form="));
    for (uri, body) in [
        ("/changes/snapshot", SNAPSHOT_TREE),
        (
            "/changes/property",
            "dataset=tank%2Fmedia&property=atime&action=set&value=off",
        ),
        ("/changes/apply", "plan=x"),
    ] {
        let (status, _) = post(&router, uri, Some(&cookie), body, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    let demo = zfsui::web::demo_router(8080);
    for uri in ["/changes/snapshot", "/changes/property", "/changes/apply"] {
        let (status, _) = post(&demo, uri, None, "plan=x", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let (_, demo_page) = text(&demo, "/datasets/demo-media/photos", None).await;
    assert!(!demo_page.contains("<h2>Changes</h2>"));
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
    let lab = Lab::new(Helper::Granting(Some(media()))).await;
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
    lab.root.after_zfs.lock().unwrap().insert(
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
    assert!(page.contains("already applied"));
    // A maintenance apply cannot take a dataset plan either.
    let (status, _) = lab.post("/maintenance/apply", Some(&cookie), &body).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(lab.root.commands().len(), 1);
}

#[tokio::test]
async fn a_single_snapshot_of_a_volume_names_one_snapshot() {
    let lab = Lab::new(Helper::Granting(Some(whole_tank()))).await;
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
    lab.root.after_zfs.lock().unwrap().insert(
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
async fn invalid_taken_or_oversized_snapshots_get_no_plan() {
    let lab = Lab::new(Helper::Granting(Some(media()))).await;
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
    // Sixty long-named children do not fit one helper request.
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

#[tokio::test]
async fn a_property_preview_shows_inheritance_and_runs_one_set() {
    let lab = Lab::new(Helper::Granting(Some(whole_tank()))).await;
    // A local override on photos shields it.
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media/photos", "compression", "off", "LOCAL", "-")
    });
    let cookie = session(&lab.router).await;
    let (status, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            "dataset=tank&property=compression&action=set&value=zstd",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Review: set compression=zstd on tank"));
    assert!(page.contains("<li>tank: lz4 (Local) → zstd (Local)</li>"));
    assert!(page.contains("<li>tank/media: lz4 (Inherited from tank), follows the change</li>"));
    assert!(
        page.contains("<li>tank/media/photos: off (Local), unchanged, keeps its own value</li>")
    );
    assert!(page.contains("<li>tank/volume: lz4 (Inherited from tank), follows the change</li>"));
    assert!(page.contains("existing blocks are not recompressed"));
    assert!(page.contains("activates the enabled pool feature feature@zstd_compress"));
    assert!(page.contains("/usr/sbin/zfs set -- compression=zstd tank"));
    assert!(lab.root.commands().is_empty());
    let fake = Fake::inventory(&["idle"]);
    fake.edit(Query::Settable, |doc| {
        set_source(doc, "tank", "compression", "zstd", "LOCAL", "-");
        set_source(doc, "tank/media/photos", "compression", "off", "LOCAL", "-");
    });
    let after = fake.readings.lock().unwrap()[&Query::Settable].clone();
    lab.root
        .after_zfs
        .lock()
        .unwrap()
        .insert(Query::Settable, after);
    let (status, page) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}", plan_id(&page)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Done: set compression=zstd on tank"));
    assert!(page.contains("<li>tank: zstd (Local)</li>"));
    assert_eq!(
        lab.root.commands(),
        [["set", "--", "compression=zstd", "tank"]]
    );
}

#[tokio::test]
async fn inherit_and_limit_previews_say_what_they_return_to() {
    let lab = Lab::new(Helper::Granting(Some(media()))).await;
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media", "compression", "zstd", "LOCAL", "-")
    });
    let cookie = session(&lab.router).await;
    let (status, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            "dataset=tank%2Fmedia&property=compression&action=inherit",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("<li>tank/media: zstd (Local) → lz4 (Inherited from tank)</li>"));
    assert!(page.contains("/usr/sbin/zfs inherit -- compression tank/media"));

    let (status, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            "dataset=tank%2Fmedia&property=quota&action=set&value=none",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(
        page.contains("<li>tank/media: 128.0 MiB (134217728 bytes) (Local) → none (Local)</li>")
    );
    assert!(page.contains("A hard limit"));
    assert!(page.contains("reports a local value of 0"));
    assert!(page.contains("<li>tank/media/photos: none (Default), unchanged</li>"));
}

#[tokio::test]
async fn unsupported_property_requests_get_no_plan() {
    let lab = Lab::new(Helper::Granting(Some(whole_tank()))).await;
    let cookie = session(&lab.router).await;
    lab.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["feature@large_blocks"]["value"] = json!("disabled");
    });
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank/locked", "atime", "off", "TEMPORARY", "-")
    });
    for (body, expected, text) in [
        (
            "dataset=tank&property=dedup&action=set&value=on",
            StatusCode::BAD_REQUEST,
            "Unknown property",
        ),
        (
            "dataset=tank&property=compression&action=set&value=gzip",
            StatusCode::BAD_REQUEST,
            "not a supported value",
        ),
        (
            "dataset=tank&property=quota&action=inherit",
            StatusCode::BAD_REQUEST,
            "never inherited",
        ),
        (
            "dataset=tank&property=atime&action=reset",
            StatusCode::BAD_REQUEST,
            "Invalid form",
        ),
        (
            "dataset=tank%2Fvolume&property=atime&action=set&value=off",
            StatusCode::BAD_REQUEST,
            "does not apply",
        ),
        (
            "dataset=tank&property=recordsize&action=set&value=1048576",
            StatusCode::CONFLICT,
            "never enables features",
        ),
        (
            "dataset=tank&property=atime&action=set&value=off",
            StatusCode::CONFLICT,
            "temporary",
        ),
        (
            "dataset=tank&property=compression&action=set&value=lz4",
            StatusCode::CONFLICT,
            "already has this value",
        ),
        (
            "dataset=tank%2Fmedia&property=compression&action=inherit",
            StatusCode::CONFLICT,
            "already has this value",
        ),
    ] {
        let (status, page) = lab.post("/changes/property", Some(&cookie), body).await;
        assert_eq!(status, expected, "{body}: {page}");
        assert!(page.contains(text), "{body}: {page}");
        assert!(!page.contains(r#"name="plan""#), "{body}");
    }
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_change_after_the_preview_stops_the_plan_in_serve() {
    let lab = Lab::new(Helper::Granting(Some(media()))).await;
    let cookie = session(&lab.router).await;
    let (_, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            "dataset=tank%2Fmedia&property=atime&action=set&value=off",
        )
        .await;
    let plan = plan_id(&page);
    // Only the parent's source changes; the effective value stays `on`.
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank", "atime", "on", "LOCAL", "-")
    });
    let (status, page) = lab
        .post("/changes/apply", Some(&cookie), &format!("plan={plan}"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert!(page.contains("changed after the preview"));
    assert!(lab.root.commands().is_empty());

    // A snapshot name taken over SSH between preview and apply.
    let (_, page) = lab
        .post("/changes/snapshot", Some(&cookie), SNAPSHOT_TREE)
        .await;
    lab.recorder.replace(
        Query::SnapshotTree("tank/media".into()),
        listing(&["tank/media/photos@daily"]),
    );
    let (status, page) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}", plan_id(&page)),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert!(page.contains("Already exists"));
    assert!(page.contains("Nothing ran."));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn the_helper_refuses_what_serve_did_not_see() {
    let lab = Lab::new(Helper::Granting(Some(media()))).await;
    let cookie = session(&lab.router).await;
    let (_, page) = lab
        .post("/changes/snapshot", Some(&cookie), SNAPSHOT_TREE)
        .await;
    // Only root sees the collision, e.g. a snapshot hidden from alice.
    lab.root.set(
        Query::SnapshotTree("tank/media".into()),
        listing(&["tank/media@daily"]),
    );
    let (status, page) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}", plan_id(&page)),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert!(page.contains("already exists"));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn plans_expire_belong_to_their_session_and_run_at_most_once() {
    let lab = Lab::new(Helper::Granting(Some(media()))).await;
    let alice = session(&lab.router).await;
    let other = session(&lab.router).await;
    let (_, page) = lab
        .post("/changes/snapshot", Some(&alice), SNAPSHOT_TREE)
        .await;
    let body = format!("plan={}", plan_id(&page));
    let (status, _) = lab.post("/changes/apply", Some(&other), &body).await;
    assert_eq!(status, StatusCode::GONE, "another session cannot use it");
    let (_, page) = lab
        .post("/changes/snapshot", Some(&alice), SNAPSHOT_TREE)
        .await;
    let second = format!("plan={}", plan_id(&page));
    lab.root.after_zfs.lock().unwrap().insert(
        Query::SnapshotTree("tank/media".into()),
        listing(&["tank/media@daily", "tank/media/photos@daily"]),
    );
    let apply = || lab.post("/changes/apply", Some(&alice), &second);
    let (a, b) = tokio::join!(apply(), apply());
    let mut codes = [a.0, b.0];
    codes.sort();
    assert_eq!(codes, [StatusCode::OK, StatusCode::GONE]);
    assert_eq!(lab.root.commands().len(), 1);

    tokio::time::pause();
    tokio::time::advance(zfsui::web::PLAN_LIFETIME + Duration::from_secs(1)).await;
    let (status, page) = lab.post("/changes/apply", Some(&alice), &body).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("older than two minutes"));
    assert_eq!(lab.root.commands().len(), 1);
}

#[tokio::test]
async fn a_lost_helper_or_native_failure_is_never_reported_as_done() {
    let lab = Lab::new(Helper::Granting(Some(media()))).await;
    let cookie = session(&lab.router).await;
    let (_, page) = lab
        .post("/changes/snapshot", Some(&cookie), SNAPSHOT_TREE)
        .await;
    let body = format!("plan={}", plan_id(&page));
    let mut lab = lab;
    let _ = lab.stop.take().unwrap().send(());
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (status, page) = lab.post("/changes/apply", Some(&cookie), &body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{page}");
    assert!(page.contains("No helper is running for your account. Nothing ran."));
    assert!(!page.contains("Done:"));
}

#[tokio::test]
async fn an_unconfirmed_change_tells_the_operator_to_check_first() {
    let lab = Lab::new(Helper::Granting(Some(media()))).await;
    let cookie = session(&lab.router).await;
    let (_, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            "dataset=tank%2Fmedia&property=atime&action=set&value=off",
        )
        .await;
    // The helper's root reading afterwards still shows the old value.
    let (status, page) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}", plan_id(&page)),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert!(page.contains("could not be read back"));
    assert!(page.contains("<li>tank/media: on (Default)</li>"));
    assert!(!page.contains("Done:"));
    assert_eq!(lab.root.commands().len(), 1);
}

#[test]
fn the_shared_settable_fixture_is_consistent() {
    let guest = guest();
    let Run::Success { stdout, .. } = settable(&guest.replies[&Query::DatasetProperties]) else {
        panic!()
    };
    let capture = zfsui::zpool::Capture::Success {
        stdout: &stdout,
        stderr: b"",
    };
    assert_eq!(zfsui::dataset::settable(capture).unwrap().len(), 6);
}

#[tokio::test]
async fn a_helper_restarted_with_less_access_runs_no_pending_plan() {
    let mut lab = Lab::new(Helper::Granting(Some(media()))).await;
    let cookie = session(&lab.router).await;
    type Restart = fn(Listen) -> Listen;
    let restarts: [(Restart, &str); 3] = [
        (
            |l| Listen {
                read_only: true,
                ..l
            },
            "--read-only",
        ),
        (|l| l, "not started with --datasets for this dataset"),
        (
            |l| Listen {
                datasets: Some(Grant {
                    name: "tank/media/photos".into(),
                    pool_guid: "6087070891990499838".into(),
                    guid: "8299729217290187709".into(),
                }),
                ..l
            },
            "or with another one",
        ),
    ];
    for (restart, text) in restarts {
        lab.restart(|l| Listen {
            datasets: Some(media()),
            ..l
        })
        .await;
        let (_, page) = lab
            .post(
                "/changes/property",
                Some(&cookie),
                "dataset=tank%2Fmedia%2Fphotos&property=atime&action=set&value=off",
            )
            .await;
        let body = format!("plan={}", plan_id(&page));
        lab.restart(restart).await;
        let (status, page) = lab.post("/changes/apply", Some(&cookie), &body).await;
        assert_ne!(status, StatusCode::OK, "{text}");
        assert!(page.contains(text), "{text}: {page}");
    }
    assert!(lab.root.commands().is_empty());
}

/// `zfsui plan` against the same readings `serve` uses.
async fn cli(recorder: &Recorder, args: &[&str]) -> (u8, String, String) {
    let plan = zfsui::cli::Plan::parse(args).unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = zfsui::cli::plan(recorder, &plan, &mut out, &mut err)
        .await
        .unwrap();
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// The preview's effect lines and command, as the browser shows them.
fn browser_lines(page: &str) -> Vec<String> {
    let mut lines: Vec<String> = page
        .split("<li>")
        .skip(1)
        .filter_map(|li| li.split_once("</li>").map(|(l, _)| l.to_owned()))
        .collect();
    let command = page.split("<pre data-command>").nth(1).unwrap();
    lines.push(command.split_once("</pre>").unwrap().0.to_owned());
    lines
}

#[tokio::test]
async fn the_terminal_shows_the_same_dataset_previews_as_the_browser() {
    let lab = Lab::new(Helper::Granting(Some(whole_tank()))).await;
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media/photos", "compression", "off", "LOCAL", "-")
    });
    let cookie = session(&lab.router).await;
    for (form, path, args) in [
        (
            "/changes/property",
            "dataset=tank&property=compression&action=set&value=zstd",
            &["set", "tank", "compression=zstd"][..],
        ),
        (
            "/changes/property",
            "dataset=tank%2Fmedia&property=quota&action=set&value=none",
            &["set", "tank/media", "quota=none"],
        ),
        (
            "/changes/snapshot",
            "dataset=tank%2Fmedia&name=daily&recursive=on",
            &["snapshot", "tank/media@daily", "--recursive"],
        ),
    ] {
        let (status, page) = lab.post(form, Some(&cookie), path).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let (code, out, err) = cli(&lab.recorder, args).await;
        assert_eq!((code, err.as_str()), (0, ""), "{args:?}");
        for line in browser_lines(&page) {
            assert!(
                out.contains(&format!("  {line}\n")),
                "{args:?}: {line}\n{out}"
            );
        }
        assert!(out.contains("zfsui plan never applies."));
    }
    let (_, out, _) = cli(
        &lab.recorder,
        &["inherit", "tank/media/photos", "compression"],
    )
    .await;
    assert!(out.contains("sudo zfsui helper --datasets tank/media/photos"));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn the_terminal_refuses_with_the_browser_reasons_and_exit_codes() {
    let lab = Lab::new(Helper::Granting(Some(whole_tank()))).await;
    let cookie = session(&lab.router).await;
    lab.recorder.replace(
        Query::SnapshotTree("tank/media".into()),
        listing(&["tank/media/photos@taken"]),
    );
    for (form, body, args, reason) in [
        (
            "/changes/snapshot",
            "dataset=tank%2Fmedia&name=taken&recursive=on",
            &["snapshot", "tank/media@taken", "--recursive"][..],
            "Already exists: tank/media/photos@taken",
        ),
        (
            "/changes/property",
            "dataset=tank&property=compression&action=set&value=gzip",
            &["set", "tank", "compression=gzip"],
            "\"gzip\" is not a supported value for compression.",
        ),
        (
            "/changes/property",
            "dataset=tank&property=quota&action=inherit",
            &["inherit", "tank", "quota"],
            "quota is cleared with none, never inherited.",
        ),
        (
            "/changes/property",
            "dataset=tank%2Fmissing&property=atime&action=set&value=off",
            &["set", "tank/missing", "atime=off"],
            "Dataset tank/missing is not in the current reading.",
        ),
        (
            "/changes/snapshot",
            "dataset=tank%2Fmedia&name=-r",
            &["snapshot", "tank/media@-r"],
            "does not start with -",
        ),
        (
            "/changes/property",
            "dataset=tank&property=compression&action=set&value=lz4",
            &["set", "tank", "compression=lz4"],
            "The dataset already has this value and source.",
        ),
    ] {
        let (_, page) = lab.post(form, Some(&cookie), body).await;
        assert!(page.contains(&reason.replace('"', "&#34;")), "{page}");
        let (code, _, err) = cli(&lab.recorder, args).await;
        assert_eq!(code, zfsui::cli::REFUSED, "{args:?}");
        assert!(err.contains(reason), "{err}");
    }
    lab.recorder
        .replace(Query::Settable, Run::Error(zfsui::zpool::ReadError::Denied));
    let (code, _, err) = cli(&lab.recorder, &["set", "tank", "atime=off"]).await;
    assert_eq!(code, zfsui::cli::FAILED);
    assert!(err.contains("Could not read dataset properties: denied."));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn clones_holds_and_snapshot_space_appear_without_a_helper() {
    let lab = Lab::new(Helper::Absent).await;
    let cookie = session(&lab.router).await;
    lab.recorder.replace(
        Query::Snapshots("tank/media".into()),
        listing(&["tank/media@daily", "tank/media@keep"]),
    );
    lab.recorder.replace(
        Query::Dependencies("tank/media".into()),
        common::helper::dependencies(
            "tank/media",
            "11342623268545973122",
            "-",
            &[
                ("tank/media@daily", "tank/media/photos", 0),
                ("tank/media@keep", "-", 1),
            ],
        ),
    );
    let (status, page) = text(&lab.router, "/datasets/tank/media", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(r#"<tr data-holds="1">"#), "{page}");
    assert!(page.contains("<td>tank/media/photos</td>"));
    assert!(page.contains(r#"data-property="usedbysnapshots""#));
    assert!(!page.contains("Could not read clones"));
    // The clone itself names its origin.
    lab.recorder.replace(
        Query::Dependencies("tank/media/photos".into()),
        common::helper::dependencies(
            "tank/media/photos",
            "8299729217290187709",
            "tank/media@daily",
            &[],
        ),
    );
    let (_, clone) = text(&lab.router, "/datasets/tank/media/photos", Some(&cookie)).await;
    let origin = clone.split(r#"data-property="origin""#).nth(1).unwrap();
    assert!(origin[..origin.find("</tr>").unwrap()].contains("tank/media@daily"));
}

#[tokio::test]
async fn unreadable_or_foreign_dependencies_are_unknown_not_absent() {
    let lab = Lab::new(Helper::Absent).await;
    let cookie = session(&lab.router).await;
    lab.recorder.replace(
        Query::Snapshots("tank/media".into()),
        listing(&["tank/media@daily"]),
    );
    for reply in [
        Run::Error(zfsui::zpool::ReadError::Denied),
        // The dataset was replaced after the inventory was read.
        common::helper::dependencies("tank/media", "42", "-", &[("tank/media@daily", "-", 1)]),
        // A record that does not belong to the selection is no proof of anything.
        common::helper::dependencies("tank/media/photos", "8299729217290187709", "-", &[]),
    ] {
        lab.recorder
            .replace(Query::Dependencies("tank/media".into()), reply);
        let (status, page) = text(&lab.router, "/datasets/tank/media", Some(&cookie)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains("Could not read clones, holds and encryption"),
            "{page}"
        );
        assert!(page.contains(r#"<tr data-holds="unknown">"#));
        assert!(!page.contains(r#"data-property="usedbysnapshots""#));
    }
}
