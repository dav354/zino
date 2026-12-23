//! Access contract of the foreground explorer, exercised without PAM or ZFS.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use common::{EMPTY, LIST, Recorder, change, guest, ok};
use zfsui::host::Query;
use zfsui::host::Run;
use zfsui::pam::{Account, LoginError, Password};
use zfsui::session::{IDLE, LIFETIME};
use zfsui::web::{App, Verifier, demo_router, router};
use zfsui::zpool::ReadError;

const HOST: &str = "127.0.0.1:8080";

/// Accepts `correct`, reports `broken-pam` as an unusable stack, denies the rest.
struct FakePam(Arc<AtomicUsize>);

impl Verifier for FakePam {
    fn verify(&self, account: &Account, password: Password) -> Result<(), LoginError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        assert_eq!(account.name, "alice");
        match password.as_bytes() {
            b"correct" => Ok(()),
            b"broken-pam" => Err(LoginError::Unavailable(19)),
            _ => Err(LoginError::Denied(7)),
        }
    }
}

struct Harness {
    app: Arc<App<Arc<Recorder>, FakePam>>,
    recorder: Arc<Recorder>,
    verifications: Arc<AtomicUsize>,
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Harness {
    fn new(list: Run) -> Self {
        Self::with_idle(list, IDLE)
    }

    fn with_idle(list: Run, idle: Duration) -> Self {
        Self::with_recorder(Recorder::new(list, ok(EMPTY)), idle)
    }

    fn with_recorder(recorder: Recorder, idle: Duration) -> Self {
        let recorder = Arc::new(recorder);
        let verifications = Arc::new(AtomicUsize::new(0));
        let account = Account {
            uid: 1000,
            name: "alice".into(),
        };
        let verifier = FakePam(verifications.clone());
        let app = App::with_timeouts(recorder.clone(), verifier, account, 8080, idle, LIFETIME);
        Self {
            app,
            recorder,
            verifications,
        }
    }

    async fn send(&self, request: Request<Body>) -> Reply {
        let response = router(self.app.clone()).oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            headers,
            body: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    async fn get(&self, uri: &str, cookie: Option<&str>) -> Reply {
        self.send(request(Method::GET, uri, cookie, None)).await
    }

    async fn login(&self, password: &str) -> Reply {
        let body = format!("password={password}");
        self.send(request(Method::POST, "/login", None, Some(&body)))
            .await
    }

    /// Sign in and return the `name=value` cookie pair.
    async fn session(&self) -> String {
        let reply = self.login("correct").await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        let cookie = reply.headers[header::SET_COOKIE].to_str().unwrap();
        cookie.split(';').next().unwrap().to_owned()
    }
}

fn request(method: Method, uri: &str, cookie: Option<&str>, form: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, HOST);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    match form {
        Some(form) => builder
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form.to_owned())),
        None => builder.body(Body::empty()),
    }
    .unwrap()
}

#[tokio::test]
async fn demo_has_no_login_session_or_switch_to_live_inventory() {
    let demo = demo_router(8080);
    for (method, path, status) in [
        (Method::GET, "/login", StatusCode::NOT_FOUND),
        (Method::POST, "/login", StatusCode::NOT_FOUND),
        (Method::POST, "/logout", StatusCode::NOT_FOUND),
        (
            Method::POST,
            "/api/v1/pools",
            StatusCode::METHOD_NOT_ALLOWED,
        ),
        (Method::POST, "/api/v1/live", StatusCode::NOT_FOUND),
        (Method::GET, "/api/v1/pools?source=live", StatusCode::OK),
    ] {
        let req = request(method, path, Some("zfsui_session=00ff"), None);
        let response = demo.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), status, "{path}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert!(!response.headers().contains_key(header::SET_COOKIE));
        if status == StatusCode::OK {
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let json: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(json["source"], "demo");
            assert_eq!(json["pools"][0]["name"], "demo-media");
        }
    }
    let wrong_port = demo_router(8888)
        .oneshot(request(Method::GET, "/", None, None))
        .await
        .unwrap();
    assert_eq!(wrong_port.status(), StatusCode::MISDIRECTED_REQUEST);
}

#[tokio::test]
async fn a_demo_parameter_cannot_bypass_live_authentication() {
    let h = Harness::new(ok(LIST));
    let api = h.get("/api/v1/pools?source=demo", None).await;
    assert_eq!(api.status, StatusCode::UNAUTHORIZED);
    assert!(h.recorder.calls().is_empty());
}

async fn inventory(h: &Harness) -> (StatusCode, Value) {
    let cookie = h.session().await;
    let reply = h.get("/api/v1/inventory", Some(&cookie)).await;
    (reply.status, serde_json::from_str(&reply.body).unwrap())
}

#[tokio::test]
async fn inventory_requires_a_session_before_any_query() {
    let h = Harness::with_recorder(guest(), IDLE);
    for cookie in [None, Some("zfsui_session=00ff")] {
        let reply = h.get("/api/v1/inventory", cookie).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
        assert!(!reply.body.contains("tank"));
    }
    assert!(h.recorder.calls().is_empty());
}

#[tokio::test]
async fn inventory_reports_every_section_from_one_round_of_fixed_queries() {
    let h = Harness::with_recorder(guest(), IDLE);
    let cookie = h.session().await;
    // Query parameters cannot select a target or a different source.
    let reply = h
        .get("/api/v1/inventory?pool=--help&source=demo", Some(&cookie))
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let body: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(
        h.recorder.calls(),
        [
            Query::Version,
            Query::PoolList,
            Query::PoolStatus,
            Query::PoolFeatures,
            Query::DatasetList,
            Query::DatasetProperties
        ]
    );
    assert_eq!(body["source"], "live");
    assert!(body["observed_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        body["versions"]["module"]["data"],
        "zfs-kmod-2.3.9-0+deb13u1"
    );
    assert_eq!(body["versions"]["mismatch"], false);

    let archive = &body["topology"]["data"]["archive"];
    let guid = archive["guid"].as_str().unwrap();
    assert_eq!(archive["state"], "DEGRADED");
    assert_eq!(
        archive["vdevs"]["mirror-0"]["vdevs"]["vdd"]["state"],
        "FAULTED"
    );
    assert_eq!(body["features"]["data"][guid]["compatibility"], "legacy");
    assert_eq!(
        body["features"]["data"][guid]["flags"]["feature@lz4_compress"],
        "disabled"
    );

    let datasets = &body["datasets"]["data"];
    assert_eq!(datasets["tank/media"]["type"], "filesystem");
    assert_eq!(datasets["tank/media"]["mounted"], true);
    assert_eq!(datasets["tank/volume"]["type"], "volume");
    assert_eq!(
        datasets["tank/volume"]["size_bytes"],
        json!({"value": 33554432, "source": {"type": "local"}})
    );
    assert!(datasets["tank/media"]["guid"].is_string());
    let media = &body["properties"]["data"]["tank/media"];
    assert_eq!(
        media["compression"],
        json!({"value": "lz4", "source": {"type": "inherited", "data": "tank"}})
    );
    assert_eq!(media["quota_bytes"]["source"], json!({"type": "local"}));
    assert_eq!(
        body["properties"]["data"]["tank/locked"]["key_status"]["value"],
        "unavailable"
    );
}

#[tokio::test]
async fn a_failed_section_keeps_the_others_and_never_leaks_diagnostics() {
    let mut runner = guest();
    runner
        .replies
        .insert(Query::PoolFeatures, Run::Error(ReadError::Denied));
    runner.replies.insert(
        Query::DatasetProperties,
        Run::Error(ReadError::UnsupportedOption),
    );
    change(&mut runner, Query::PoolStatus, |doc| {
        doc["output_version"]["vers_major"] = json!(9)
    });
    let (status, body) = inventory(&Harness::with_recorder(runner, IDLE)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["features"], json!({"error": "denied"}));
    assert_eq!(body["properties"], json!({"error": "unsupported_option"}));
    assert_eq!(body["topology"], json!({"error": "unsupported_version"}));
    assert_eq!(body["pools"]["data"].as_array().unwrap().len(), 2);
    assert!(body["datasets"]["data"]["tank/media/photos"].is_object());
}

#[tokio::test]
async fn without_either_listing_the_inventory_is_an_error() {
    let mut runner = guest();
    runner
        .replies
        .insert(Query::PoolList, Run::Error(ReadError::Denied));
    runner
        .replies
        .insert(Query::DatasetList, Run::Error(ReadError::Denied));
    let (status, body) = inventory(&Harness::with_recorder(runner, IDLE)).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["pools"], json!({"error": "denied"}));
    assert_eq!(body["datasets"], json!({"error": "denied"}));
    assert!(body["versions"]["userland"]["data"].is_string());
}

#[tokio::test]
async fn demo_inventory_is_synthetic_and_shaped_like_the_live_one() {
    let reply = demo_router(8080)
        .oneshot(request(
            Method::GET,
            "/api/v1/inventory?source=live",
            None,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(reply.status(), StatusCode::OK);
    let bytes = reply.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["source"], "demo");
    assert_eq!(body["observed_at"], Value::Null);
    for section in ["pools", "topology", "features", "datasets", "properties"] {
        assert!(body[section].get("data").is_some(), "{section}");
    }
    assert_eq!(
        body["topology"]["data"]["demo-backup"]["vdevs"]["mirror-0"]["vdevs"]["sdf"]["state"],
        "FAULTED"
    );
    assert_eq!(body["datasets"]["data"]["demo-media/vm"]["type"], "volume");
    let names: Vec<_> = body["pools"]["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| &p["name"])
        .collect();
    assert_eq!(names, ["demo-media", "demo-backup"]);
}

#[tokio::test]
async fn detail_pages_require_a_session_before_any_query() {
    let h = Harness::with_recorder(guest(), IDLE);
    for path in ["/pools/tank", "/datasets/tank/media", "/datasets/--help"] {
        let reply = h.get(path, None).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{path}");
        assert_eq!(reply.headers[header::LOCATION], "/login");
    }
    assert!(h.recorder.calls().is_empty());
}

#[tokio::test]
async fn the_tree_lists_pools_and_nested_datasets_in_component_order() {
    let h = Harness::with_recorder(guest(), IDLE);
    let cookie = h.session().await;
    let page = h.get("/", Some(&cookie)).await;
    let links: Vec<&str> = page
        .body
        .match_indices("href=\"/")
        .map(|(i, _)| {
            let rest = &page.body[i + 6..];
            &rest[..rest.find('"').unwrap()]
        })
        .collect();
    let tree: Vec<&str> = links
        .iter()
        .copied()
        .skip_while(|l| *l != "/")
        .skip(1)
        .take_while(|l| l.starts_with("/pools/") || l.starts_with("/datasets/"))
        .collect();
    assert_eq!(
        tree,
        [
            "/pools/archive",
            "/pools/tank",
            "/datasets/tank/locked",
            "/datasets/tank/media",
            "/datasets/tank/media/photos",
            "/datasets/tank/volume",
        ]
    );
    // Healthy probes stay off the dashboard; the settings page lists them all.
    assert!(!page.body.contains("Pool features"));
    let settings = h.get("/settings", Some(&cookie)).await.body;
    for label in ["OpenZFS tools", "zfs-2.3.9-0+deb13u1", "Pool features"] {
        assert!(settings.contains(label), "{label}");
    }
}

#[tokio::test]
async fn differing_tool_and_module_versions_are_shown_side_by_side() {
    let mut runner = guest();
    runner.replies.insert(
        Query::Version,
        ok(b"zfs-2.3.9-0+deb13u1\nzfs-kmod-2.3.8-1\n"),
    );
    let h = Harness::with_recorder(runner, IDLE);
    let cookie = h.session().await;
    let page = h.get("/", Some(&cookie)).await.body;
    for fragment in [
        "zfs-2.3.9-0+deb13u1",
        "zfs-kmod-2.3.8-1",
        r#"data-check="warning""#,
    ] {
        assert!(page.contains(fragment), "missing {fragment}");
    }
    // A mismatch is evidence, not a verdict: every query still runs and renders.
    assert!(page.contains(r#"data-pool="archive""#));
}

#[tokio::test]
async fn the_pool_page_shows_member_states_and_its_own_feature_flags() {
    let h = Harness::with_recorder(guest(), IDLE);
    let cookie = h.session().await;
    let page = h.get("/pools/archive", Some(&cookie)).await;
    assert_eq!(page.status, StatusCode::OK);
    for fragment in [
        r#"<tr data-vdev="mirror-0">"#,
        "DEGRADED",
        "FAULTED",
        r#"<tr data-feature="feature@lz4_compress">"#,
        "legacy",
        r#"href="/pools/archive" aria-current="page""#,
        r#"href="/pools/archive">Refresh</a>"#,
    ] {
        assert!(page.body.contains(fragment), "missing {fragment}");
    }
    let row = |name: &str| {
        page.body
            .split(&format!("data-vdev=\"{name}\""))
            .nth(1)
            .unwrap()
            .split("</tr>")
            .next()
            .unwrap()
            .to_owned()
    };
    assert!(row("vdd").contains("FAULTED"));
    assert!(row("vdc").contains("ONLINE"));
    let tank = h.get("/pools/tank", Some(&cookie)).await;
    let flag = tank
        .body
        .split("data-feature=\"feature@lz4_compress\"")
        .nth(1)
        .unwrap();
    assert!(flag[..flag.find("</tr>").unwrap()].contains("active"));
}

#[tokio::test]
async fn dataset_pages_label_property_origins_without_naming_an_actor() {
    let h = Harness::with_recorder(guest(), IDLE);
    let cookie = h.session().await;
    let row = |body: &str, property: &str| {
        let rest = body
            .split(&format!("data-property=\"{property}\""))
            .nth(1)
            .unwrap();
        rest[..rest.find("</tr>").unwrap()].to_owned()
    };
    let media = h
        .get("/datasets/tank/media?tab=properties", Some(&cookie))
        .await
        .body;
    assert!(row(&media, "compression").contains("Inherited from tank"));
    assert!(row(&media, "quota").contains(r#"data-bytes="134217728""#));
    assert!(row(&media, "quota").contains("Local"));
    let media = h.get("/datasets/tank/media", Some(&cookie)).await.body;
    assert!(row(&media, "mounted").contains("yes"));
    assert!(media.contains(r#"href="/pools/tank">Pool tank</a>"#));
    let photos = h
        .get("/datasets/tank/media/photos", Some(&cookie))
        .await
        .body;
    assert!(row(&photos, "mounted").contains("no"));
    assert!(row(&photos, "mountpoint").contains("Inherited from tank/media"));
    let volume = h.get("/datasets/tank/volume", Some(&cookie)).await.body;
    assert!(volume.contains("<dd>Volume</dd>"));
    assert!(row(&volume, "volsize").contains("32.0 MiB"));
    assert!(!volume.contains("data-property=\"mounted\""));
    let locked = h
        .get("/datasets/tank/locked?tab=encryption", Some(&cookie))
        .await
        .body;
    assert!(row(&locked, "keystatus").contains("unavailable"));
    let locked = h.get("/datasets/tank/locked", Some(&cookie)).await.body;
    assert!(row(&locked, "mounted").contains("no"));
}

fn snapshot_reply(probe: &str) -> Run {
    let reading = common::dataset_probe(probe);
    Run::Success {
        stdout: reading["stdout"].as_str().unwrap().as_bytes().to_vec(),
        stderr: reading["stderr"].as_str().unwrap().as_bytes().to_vec(),
    }
}

#[tokio::test(start_paused = true)]
async fn snapshots_refresh_independently_of_the_cached_inventory() {
    let h = Harness::with_recorder(guest(), IDLE);
    let path = "/datasets/tank/media?tab=snapshots";
    assert_eq!(h.get(path, None).await.status, StatusCode::SEE_OTHER);
    assert!(h.recorder.calls().is_empty());
    let cookie = h.session().await;
    let query = Query::Snapshots("tank/media".into());
    h.recorder
        .replace(query.clone(), snapshot_reply("empty-alice"));
    let empty = h.get(path, Some(&cookie)).await.body;
    assert!(empty.contains("No snapshots on this dataset."));
    h.recorder
        .replace(query.clone(), snapshot_reply("depth-one"));
    let page = h.get(path, Some(&cookie)).await.body;
    assert!(page.contains("tank/media@daily"));
    assert!(page.contains(r#"datetime="2026-12-20T17:45:06Z""#));
    assert!(!page.contains("No snapshots on this dataset."));
    h.recorder.edit(Query::DatasetList, |doc| {
        doc["datasets"]["tank/media"]["properties"]["guid"]["value"] = json!("42");
    });
    let replaced = h.get(path, Some(&cookie)).await.body;
    assert!(replaced.contains("Could not read snapshots: inconsistent identity."));
    assert!(!replaced.contains("tank/media@daily"));
    h.recorder.replace(query, Run::Error(ReadError::Denied));
    let denied = h.get(path, Some(&cookie)).await.body;
    assert!(denied.contains("Could not read snapshots: denied."));
    assert!(!denied.contains("No snapshots on this dataset."));
    assert!(!denied.contains("tank/media@daily"));
}

#[tokio::test]
async fn inconsistent_snapshot_records_do_not_become_an_empty_list() {
    let h = Harness::with_recorder(guest(), IDLE);
    let cookie = h.session().await;
    let query = Query::Snapshots("tank/media".into());
    for (field, value) in [
        ("/name", "tank/media@other"),
        ("/dataset", "tank/media-old"),
        ("/snapshot_name", "other"),
        ("/pool", "other"),
        ("/type", "FILESYSTEM"),
        ("/properties/creation/value", "yesterday"),
        ("/properties/creation/value", "253402300800"),
        ("/properties/creation/value", "18446744073709551615"),
        ("/properties/guid/value", "-"),
    ] {
        h.recorder
            .replace(query.clone(), snapshot_reply("depth-one"));
        h.recorder.edit(query.clone(), |doc| {
            *doc["datasets"]["tank/media@daily"]
                .pointer_mut(field)
                .unwrap() = json!(value);
        });
        let page = h
            .get("/datasets/tank/media?tab=snapshots", Some(&cookie))
            .await;
        assert_eq!(page.status, StatusCode::OK);
        assert!(page.body.contains("Could not read snapshots:"), "{field}");
        assert!(!page.body.contains("No snapshots on this dataset."));
        let summary = h.get("/datasets/tank/media", Some(&cookie)).await;
        assert!(summary.body.contains("data-property=\"mounted\""));
    }
}

#[tokio::test]
async fn a_malformed_inventory_name_never_reaches_a_snapshot_query() {
    let mut runner = guest();
    change(&mut runner, Query::DatasetList, |doc| {
        let mut record = doc["datasets"]["tank"].take();
        record["name"] = json!("--help");
        record["pool"] = json!("--help");
        doc["datasets"].as_object_mut().unwrap().remove("tank");
        doc["datasets"]["--help"] = record;
    });
    let h = Harness::with_recorder(runner, IDLE);
    let cookie = h.session().await;
    let page = h.get("/datasets/--help?tab=snapshots", Some(&cookie)).await;
    assert!(
        page.body
            .contains("Could not read snapshots: inconsistent identity.")
    );
    assert!(
        !h.recorder
            .calls()
            .iter()
            .any(|q| matches!(q, Query::Snapshots(_)))
    );
}

#[tokio::test(start_paused = true)]
async fn a_vanished_selection_is_explained_and_never_replaced() {
    let h = Harness::with_recorder(guest(), IDLE);
    let cookie = h.session().await;
    assert_eq!(
        h.get("/datasets/tank/media/photos", Some(&cookie))
            .await
            .status,
        StatusCode::OK
    );
    for query in [Query::DatasetList, Query::DatasetProperties] {
        h.recorder.edit(query, |doc| {
            doc["datasets"]
                .as_object_mut()
                .unwrap()
                .remove("tank/media/photos");
        });
    }
    tokio::time::advance(zfsui::live::BUSY).await;
    let gone = h.get("/datasets/tank/media/photos", Some(&cookie)).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    assert!(
        gone.body
            .contains("Dataset tank/media/photos is not in the current reading.")
    );
    // The stylesheet also mentions the selector; only an attribute counts.
    assert!(!gone.body.contains(r#"" aria-current="page""#));
    assert!(!gone.body.contains("data-dataset="));
    for path in [
        "/pools/gone",
        "/pools/--help",
        "/datasets/tank/media-old",
        "/datasets/--help",
        "/datasets/tank/media@daily",
    ] {
        assert_eq!(
            h.get(path, Some(&cookie)).await.status,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    // All subsequent misses reuse the same fixed probes; no target reaches a command.
    let calls = h.recorder.calls();
    assert_eq!(calls.len(), 7 * 2 + 2);
    assert_eq!(calls[6], Query::TaskStatus);
    assert_eq!(calls[7], Query::Snapshots("tank/media/photos".into()));
    assert_eq!(calls[8], Query::Dependencies("tank/media/photos".into()));
    assert_eq!(calls[..7], calls[9..]);
}

#[tokio::test(start_paused = true)]
async fn a_failed_refresh_keeps_the_last_reading_marked_stale() {
    let h = Harness::with_recorder(guest(), IDLE);
    let cookie = h.session().await;
    assert!(
        h.get("/", Some(&cookie))
            .await
            .body
            .contains(r#"data-section="pools" data-stale="false">"#)
    );
    for query in [
        Query::PoolList,
        Query::DatasetList,
        Query::DatasetProperties,
    ] {
        h.recorder.replace(query, Run::Error(ReadError::Denied));
    }
    tokio::time::advance(zfsui::live::BUSY).await;
    let page = h.get("/", Some(&cookie)).await;
    assert!(page.body.contains("Could not read pools: denied."));
    assert!(
        page.body
            .contains("Showing the last successful reading from 20")
    );
    assert!(
        page.body
            .contains(r#"data-section="pools" data-stale="true">"#)
    );
    assert!(page.body.contains(r#"data-pool="archive""#));
    assert!(page.body.contains(r#"data-check="stale""#));
    let detail = h.get("/datasets/tank/media", Some(&cookie)).await;
    assert_eq!(detail.status, StatusCode::OK);
    assert!(detail.body.contains("Could not read datasets: denied."));

    let api = h.get("/api/v1/inventory", Some(&cookie)).await;
    assert_eq!(api.status, StatusCode::BAD_GATEWAY);
    let body: Value = serde_json::from_str(&api.body).unwrap();
    assert_eq!(body["pools"]["error"], "denied");
    assert_eq!(body["pools"]["stale"]["data"].as_array().unwrap().len(), 2);
    assert!(
        body["pools"]["stale"]["observed_at"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
    assert!(body["topology"].get("stale").is_none());
}

#[tokio::test]
async fn the_pool_summary_shares_the_retained_pool_list() {
    let h = Harness::with_recorder(guest(), IDLE);
    let cookie = h.session().await;
    // Never read successfully yet: an error without stale data.
    h.recorder
        .replace(Query::PoolList, Run::Error(ReadError::Denied));
    let first: Value =
        serde_json::from_str(&h.get("/api/v1/pools", Some(&cookie)).await.body).unwrap();
    assert!(first.get("stale").is_none());
    // A successful inventory read fills the memory the summary falls back to.
    h.recorder
        .replace(Query::PoolList, guest().replies[&Query::PoolList].clone());
    assert_eq!(
        h.get("/api/v1/inventory", Some(&cookie)).await.status,
        StatusCode::OK
    );
    h.recorder
        .replace(Query::PoolList, Run::Error(ReadError::Denied));
    let api = h.get("/api/v1/pools", Some(&cookie)).await;
    assert_eq!(api.status, StatusCode::BAD_GATEWAY);
    let body: Value = serde_json::from_str(&api.body).unwrap();
    assert_eq!(body["error"], "denied");
    assert!(body.get("pools").is_none());
    assert_eq!(body["stale"]["pools"].as_array().unwrap().len(), 2);
    assert!(
        body["stale"]["observed_at"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
}

#[tokio::test(start_paused = true)]
async fn stale_datasets_never_borrow_properties_of_a_replacement() {
    let h = Harness::with_recorder(guest(), IDLE);
    let cookie = h.session().await;
    h.get("/", Some(&cookie)).await;
    tokio::time::advance(zfsui::live::BUSY).await;
    // tank/media was destroyed and recreated while the listing is failing.
    h.recorder
        .replace(Query::DatasetList, Run::Error(ReadError::TimedOut));
    h.recorder.edit(Query::DatasetProperties, |doc| {
        doc["datasets"]["tank/media"]["properties"]["guid"]["value"] = json!("42");
    });
    let page = h.get("/datasets/tank/media", Some(&cookie)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body
            .contains("describes a different dataset with this name")
    );
    assert!(!page.body.contains("data-property=\"compression\""));
    assert!(
        !h.recorder
            .calls()
            .iter()
            .any(|q| matches!(q, Query::Snapshots(_)))
    );
}

#[tokio::test]
async fn demo_pages_stay_synthetic_and_marked_on_every_view() {
    let demo = demo_router(8080);
    for (path, fragment) in [
        ("/", "demo-backup"),
        ("/settings", "Simulated in memory"),
        ("/pools/demo-backup", r#"data-vdev="sdf""#),
        (
            "/datasets/demo-media/photos?tab=properties",
            "Inherited from demo-media",
        ),
        ("/datasets/demo-media/vm", "<dd>Volume</dd>"),
    ] {
        let reply = demo
            .clone()
            .oneshot(request(Method::GET, path, None, None))
            .await
            .unwrap();
        assert_eq!(reply.status(), StatusCode::OK, "{path}");
        let bytes = reply.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(body.contains("Demo · synthetic data"), "{path}");
        assert!(body.contains(fragment), "{path}: {fragment}");
        assert!(body.contains(r#"aria-controls="panel-body""#), "{path}");
    }
    let missing = demo
        .oneshot(request(Method::GET, "/datasets/tank", None, None))
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn anonymous_requests_see_no_inventory_and_run_nothing() {
    let h = Harness::new(ok(LIST));
    let page = h.get("/", None).await;
    assert_eq!(page.status, StatusCode::SEE_OTHER);
    assert_eq!(page.headers[header::LOCATION], "/login");
    let login = h.get("/login", None).await;
    assert!(login.body.contains("Password for <strong>alice</strong>"));
    let api = h.get("/api/v1/pools", None).await;
    assert_eq!(api.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        serde_json::from_str::<Value>(&api.body).unwrap(),
        json!({"error": "unauthenticated"})
    );
    let forged = h.get("/api/v1/pools", Some("zfsui_session=00ff")).await;
    assert_eq!(forged.status, StatusCode::UNAUTHORIZED);
    assert!(h.recorder.calls().is_empty());
}

#[tokio::test]
async fn wrong_and_unavailable_logins_create_no_session() {
    let h = Harness::new(ok(LIST));
    let denied = h.login("wrong").await;
    assert_eq!(denied.status, StatusCode::UNAUTHORIZED);
    assert!(denied.body.contains("Sign-in failed."));
    assert!(!denied.body.contains("wrong"));
    let unavailable = h.login("broken-pam").await;
    assert_eq!(unavailable.status, StatusCode::SERVICE_UNAVAILABLE);
    for reply in [denied, unavailable] {
        assert!(!reply.headers.contains_key(header::SET_COOKIE));
    }
    assert_eq!(h.verifications.load(Ordering::SeqCst), 2);
    assert!(h.recorder.calls().is_empty());
}

#[tokio::test]
async fn the_session_cookie_is_scoped_to_this_site() {
    let h = Harness::new(ok(LIST));
    let reply = h.login("correct").await;
    assert_eq!(reply.headers[header::LOCATION], "/");
    let cookie = reply.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(
        cookie.contains("; Path=/; HttpOnly; SameSite=Strict"),
        "{cookie}"
    );
}

#[tokio::test]
async fn api_and_dashboard_agree_with_the_captured_pool() {
    let h = Harness::new(ok(LIST));
    let cookie = h.session().await;
    let api = h.get("/api/v1/pools", Some(&cookie)).await;
    assert_eq!(api.status, StatusCode::OK);
    let body: Value = serde_json::from_str(&api.body).unwrap();
    assert_eq!(
        body["pools"],
        json!([{
            "guid": "2782408555610479018", "name": "tank", "health": "ONLINE",
            "size_bytes": 1006632960u64, "allocated_bytes": 125952, "free_bytes": 1006507008u64,
        }])
    );
    assert!(body["observed_at"].as_str().unwrap().ends_with('Z'));

    let page = h.get("/", Some(&cookie)).await;
    assert_eq!(page.status, StatusCode::OK);
    for fragment in [
        r#"data-pool="tank" data-guid="2782408555610479018""#,
        r#"data-bytes="1006632960""#,
        "960.0 MiB",
        "123.0 KiB",
        "ONLINE",
        "read-only",
    ] {
        assert!(page.body.contains(fragment), "missing {fragment}");
    }
}

#[tokio::test]
async fn an_empty_host_is_not_an_error() {
    let h = Harness::new(ok(b""));
    let cookie = h.session().await;
    let api = h.get("/api/v1/pools", Some(&cookie)).await;
    assert_eq!(
        serde_json::from_str::<Value>(&api.body).unwrap()["pools"],
        json!([])
    );
    let page = h.get("/", Some(&cookie)).await;
    assert!(page.body.contains("No imported pools."));
    assert!(!page.body.contains("<p role=\"alert\">"));
}

#[tokio::test]
async fn a_failed_reading_is_an_error_not_an_empty_inventory() {
    for (error, code) in [
        (ReadError::TimedOut, "timed_out"),
        (ReadError::Denied, "denied"),
        (ReadError::Unavailable, "unavailable"),
        (ReadError::UnsupportedOption, "unsupported_option"),
    ] {
        let h = Harness::new(Run::Error(error));
        let cookie = h.session().await;
        let api = h.get("/api/v1/pools", Some(&cookie)).await;
        assert_eq!(api.status, StatusCode::BAD_GATEWAY);
        let body: Value = serde_json::from_str(&api.body).unwrap();
        assert_eq!(body["error"], code);
        assert!(body.get("pools").is_none());
        let page = h.get("/", Some(&cookie)).await;
        assert!(page.body.contains(&format!(
            "Could not read pools: {}.",
            code.replace('_', " ")
        )));
        assert!(!page.body.contains("No imported pools."));
    }
}

#[tokio::test]
async fn write_attempts_are_refused_without_running_commands() {
    let h = Harness::new(ok(LIST));
    let cookie = h.session().await;
    for (method, uri) in [
        (Method::POST, "/api/v1/pools"),
        (Method::PUT, "/api/v1/pools"),
        (Method::DELETE, "/api/v1/pools"),
        (Method::POST, "/api/v1/pools/tank/scrub"),
        (Method::PATCH, "/api/v1/pools/tank"),
        (Method::POST, "/api/v1/pools/tank/upgrade"),
        (Method::POST, "/api/v1/inventory"),
        (Method::PUT, "/api/v1/inventory"),
        (Method::GET, "/api/v1/inventory/tank"),
        (Method::GET, "/api/v1/pools/--help"),
    ] {
        let reply = h
            .send(request(
                method.clone(),
                uri,
                Some(&cookie),
                Some("compression=lz4"),
            ))
            .await;
        assert!(
            matches!(
                reply.status,
                StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
            ),
            "{method} {uri}: {}",
            reply.status
        );
    }
    assert!(h.recorder.calls().is_empty());
}

#[tokio::test]
async fn foreign_hosts_and_origins_are_refused() {
    let h = Harness::new(ok(LIST));
    let cookie = h.session().await;
    for host in ["evil.example:8080", "127.0.0.1:9999", "127.0.0.1"] {
        let mut request = request(Method::GET, "/api/v1/pools", Some(&cookie), None);
        request
            .headers_mut()
            .insert(header::HOST, host.parse().unwrap());
        assert_eq!(
            h.send(request).await.status,
            StatusCode::MISDIRECTED_REQUEST,
            "{host}"
        );
    }
    let mut missing = request(Method::GET, "/api/v1/pools", Some(&cookie), None);
    missing.headers_mut().remove(header::HOST);
    assert_eq!(
        h.send(missing).await.status,
        StatusCode::MISDIRECTED_REQUEST
    );

    let before = h.verifications.load(Ordering::SeqCst);
    let mut cross = request(Method::POST, "/login", None, Some("password=correct"));
    cross
        .headers_mut()
        .insert(header::ORIGIN, "http://evil.example".parse().unwrap());
    assert_eq!(h.send(cross).await.status, StatusCode::FORBIDDEN);
    assert_eq!(h.verifications.load(Ordering::SeqCst), before);

    let mut same = request(Method::POST, "/login", None, Some("password=correct"));
    same.headers_mut()
        .insert(header::ORIGIN, format!("http://{HOST}").parse().unwrap());
    assert_eq!(h.send(same).await.status, StatusCode::SEE_OTHER);
    assert_eq!(
        h.recorder.calls().len(),
        0,
        "only the refused API calls were attempted"
    );
}

#[tokio::test]
async fn logout_ends_the_session() {
    let h = Harness::new(ok(LIST));
    let cookie = h.session().await;
    let logout = h
        .send(request(Method::POST, "/logout", Some(&cookie), None))
        .await;
    assert_eq!(logout.headers[header::LOCATION], "/login");
    assert!(
        logout.headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    assert_eq!(
        h.get("/api/v1/pools", Some(&cookie)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert!(h.recorder.calls().is_empty());
}

#[tokio::test]
async fn idle_sessions_expire() {
    let h = Harness::with_idle(ok(LIST), Duration::from_millis(50));
    let cookie = h.session().await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        h.get("/api/v1/pools", Some(&cookie)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert!(h.recorder.calls().is_empty());
}

#[tokio::test]
async fn every_response_carries_protective_headers() {
    let h = Harness::new(ok(LIST));
    for reply in [
        h.get("/login", None).await,
        h.get("/api/v1/pools", None).await,
    ] {
        assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(reply.headers[header::X_FRAME_OPTIONS], "DENY");
        assert_eq!(reply.headers[header::REFERRER_POLICY], "same-origin");
        let csp = reply.headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        assert!(csp.starts_with("default-src 'none'"));
    }
}

#[tokio::test]
async fn host_data_is_escaped_in_html() {
    let list = String::from_utf8(LIST.to_vec())
        .unwrap()
        .replace("\"ONLINE\"", "\"<script>x</script>\"");
    let h = Harness::new(ok(list.as_bytes()));
    let cookie = h.session().await;
    let page = h.get("/", Some(&cookie)).await;
    assert!(!page.body.contains("<script>"));
    assert!(page.body.contains("&#60;script&#62;") || page.body.contains("&lt;script&gt;"));
}

/// Holds each check until the test releases it.
struct SlowPam {
    started: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Verifier for SlowPam {
    fn verify(&self, _: &Account, _: Password) -> Result<(), LoginError> {
        self.started.send(()).unwrap();
        self.release.lock().unwrap().recv().unwrap();
        Ok(())
    }
}

#[tokio::test]
async fn a_second_sign_in_is_refused_while_another_is_checked() {
    let (started, checking) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let account = Account {
        uid: 1000,
        name: "alice".into(),
    };
    let verifier = SlowPam {
        started,
        release: std::sync::Mutex::new(released),
    };
    let app = App::with_timeouts(
        Arc::new(Recorder::new(ok(LIST), ok(EMPTY))),
        verifier,
        account,
        8080,
        IDLE,
        LIFETIME,
    );
    let login = || request(Method::POST, "/login", None, Some("password=correct"));
    let first = tokio::spawn(router(app.clone()).oneshot(login()));
    let checking = tokio::task::spawn_blocking(move || {
        checking.recv().unwrap();
        checking
    })
    .await
    .unwrap();
    let second = router(app.clone()).oneshot(login()).await.unwrap();
    assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(second.headers().get(header::SET_COOKIE).is_none());
    assert!(checking.try_recv().is_err(), "no second PAM transaction");
    release.send(()).unwrap();
    let first = first.await.unwrap().unwrap();
    assert_eq!(first.status(), StatusCode::SEE_OTHER);
    // The next attempt is checked again.
    release.send(()).unwrap();
    let third = router(app).oneshot(login()).await.unwrap();
    assert_eq!(third.status(), StatusCode::SEE_OTHER);
}
