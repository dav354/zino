//! The workspace: page parts, dialogs without scripts, ended sessions and changes on an invented NAS.

mod accounts;
mod host;
mod missing;
mod mountpoint;
mod nfsd;
mod permissions;
mod samba;
mod schedules;
mod selftests;
mod shares;
mod snapshots;
mod together;
mod upgrade;

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::json;
use tower::ServiceExt;

use crate::common::guest;
use crate::common::helper::Scratch;
use crate::common::helper::{Fake, granted, media};
use crate::common::lab::Lab;
use crate::common::nas::{self, Nas, Trouble};
use crate::common::router::{HOST, Pam, plan_id, post, reason, session, text};
use zino_core::query::{Query, Run, Runner};
use zino_core::zpool::ReadError;
use zino_helper::Listen;

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

/// A request as HTMX sends it, with `headers` naming the target or the reason.
async fn htmx(
    router: &Router,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    headers: &[(&str, &str)],
    body: &str,
) -> Reply {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    let request = builder.body(Body::from(body.to_owned())).unwrap();
    let reply = router.clone().oneshot(request).await.unwrap();
    let (status, headers) = (reply.status(), reply.headers().clone());
    let bytes = reply.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8(bytes.to_vec()).unwrap();
    Reply {
        status,
        headers,
        body,
    }
}

const WORKSPACE: &[(&str, &str)] = &[("hx-request", "true"), ("hx-target", "workspace")];
const DIALOG: &[(&str, &str)] = &[("hx-request", "true"), ("hx-target", "dialog-body")];
const RESTORE: &[(&str, &str)] = &[("hx-history-restore-request", "true")];

/// `serve` whose helper allows changes in `tank/media`.
fn lab() -> Lab {
    let mut recorder = guest();
    let root = Fake::inventory(&["idle"]);
    for query in [Query::Settable, Query::PoolFeatures] {
        let reading = root.reading(&query);
        recorder.replies.insert(query, reading);
    }
    Lab::start(recorder, root, |listen| {
        Some(Listen {
            grants: granted(Some(&media())),
            ..listen
        })
    })
}

/// A signed-in session on the invented NAS, whose helper allows changes in `demo-media`.
struct Site {
    router: Router,
    cookie: String,
    nas: Arc<Nas>,
    _scratch: Scratch,
}

impl Site {
    async fn open() -> Self {
        Self::with(Nas::default()).await
    }

    async fn with(nas: Nas) -> Self {
        let scratch = Scratch::new();
        let nas = Arc::new(nas);
        let router = nas::open_with(nas.clone(), Pam, &scratch.0.join("nas"), 8080).await;
        let cookie = session(&router).await;
        Self {
            router,
            cookie,
            nas,
            _scratch: scratch,
        }
    }

    /// Let these commands fail from now on, by their beginning.
    fn fail(&self, command: &str) {
        self.nas.trouble(Trouble {
            commands: vec![command.into()],
            ..Trouble::default()
        });
    }

    async fn get(&self, uri: &str) -> (StatusCode, String) {
        shown(text(&self.router, uri, Some(&self.cookie)).await)
    }

    async fn post(&self, uri: &str, body: &str) -> (StatusCode, String) {
        shown(post(&self.router, uri, Some(&self.cookie), body, None).await)
    }
}

/// No page may show the marks that stand for code in a message.
fn shown((status, page): (StatusCode, String)) -> (StatusCode, String) {
    let html = page.trim_start().starts_with('<');
    assert!(!(html && page.contains('`')), "{page}");
    (status, page)
}

#[tokio::test]
async fn a_snapshot_starts_with_a_free_name_from_the_clock() {
    let site = Site::open().await;
    let address = "/changes/snapshot?dataset=demo-media/downloads";
    let proposed = async || {
        let (_, form) = site.get(address).await;
        let name = form.split(r#"name="name""#).nth(1).unwrap();
        name.split('"').nth(1).unwrap().to_owned()
    };
    // The minute may end while the test runs.
    for _ in 0..3 {
        let name = proposed().await;
        let time = name.strip_prefix("manual-").unwrap();
        let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
        assert!(time.split('-').take(4).all(digits), "{name}");
        let taken = format!("snapshot -- demo-media/downloads@{name}");
        assert!(site.nas.by_hand(&taken), "{taken}");
        let next = proposed().await;
        assert_ne!(next, name);
        if next == format!("{name}-2") {
            return;
        }
    }
    panic!("no name got a number");
}

#[tokio::test]
async fn a_clone_that_loses_the_protection_of_its_source_is_reviewed_with_a_warning() {
    let site = Site::open().await;
    for command in [
        "set -- setuid=off demo-media/library",
        "set -- devices=off demo-media/library",
        "set -- devices=off demo-media/photos",
        "snapshot -- demo-media/library@kept",
    ] {
        assert!(site.nas.by_hand(command), "{command}");
    }
    for (target, lost) in [
        ("demo-media/copy", Some("setuid=off and devices=off")),
        ("demo-media/photos/copy", Some("setuid=off")),
        ("demo-media/library/copy", None),
    ] {
        let form = format!("snapshot=demo-media/library@kept&target={target}");
        let (status, page) = site.post("/changes/clone", &form).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let warning = |lost| format!("demo-media/library has {lost}, but the clone inherits");
        match lost {
            Some(lost) => assert!(page.contains(&warning(lost)), "{target}: {page}"),
            None => assert!(!page.contains("but the clone inherits"), "{target}"),
        }
    }
}

#[tokio::test]
async fn pages_need_no_inline_styles_or_scripts() {
    let site = Site::open().await;
    for uri in [
        "/",
        "/history",
        "/host",
        "/schedules",
        "/shares",
        "/shares/add",
        "/pools/demo-backup",
        "/datasets/demo-media/photos",
        "/datasets/demo-media/photos?tab=snapshots",
        "/snapshots/demo-media/photos@daily",
        "/changes/create?dataset=demo-media",
        "/changes/snapshot?dataset=demo-media",
        "/changes/mountpoint?dataset=demo-media",
        "/changes/restore?snapshot=demo-media/photos@daily",
        "/changes/property?dataset=demo-media&property=quota",
    ] {
        let reply = htmx(&site.router, Method::GET, uri, Some(&site.cookie), &[], "").await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}");
        let csp = reply.headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        assert!(csp.contains("style-src 'self';") && !csp.contains("unsafe-"));
        for inline in [" style=", "<style", " onclick=", "<script>"] {
            assert!(!reply.body.contains(inline), "{uri}: {inline}");
        }
        // Everything a page loads is embedded and served with its own type.
        for part in reply.body.split("/static/").skip(1) {
            let file = part.split('"').next().unwrap();
            let asset = format!("/static/{file}");
            let asset = htmx(&site.router, Method::GET, &asset, None, &[], "").await;
            assert_eq!(asset.status, StatusCode::OK, "{file}");
            let kind = asset.headers[header::CONTENT_TYPE].to_str().unwrap();
            let expected = match file.rsplit_once('.') {
                Some((_, "css")) => "text/css",
                Some((_, "svg")) => "image/svg+xml",
                _ => "text/javascript",
            };
            assert!(kind.starts_with(expected), "{file}: {kind}");
        }
    }
}

#[tokio::test]
async fn htmx_neither_evaluates_code_nor_stores_pages() {
    let (_, page) = Site::open().await.get("/").await;
    let config = page.split(r#"content='{"#).nth(1).unwrap();
    let config = format!("{{{}", config.split('\'').next().unwrap());
    let config: serde_json::Value = serde_json::from_str(&config).unwrap();
    for (key, value) in [
        ("allowEval", json!(false)),
        ("allowScriptTags", json!(false)),
        ("includeIndicatorStyles", json!(false)),
        ("selfRequestsOnly", json!(true)),
        ("historyCacheSize", json!(0)),
    ] {
        assert_eq!(config[key], value, "{key}");
    }
}

#[tokio::test]
async fn htmx_gets_only_the_part_it_asked_for() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let uri = "/datasets/tank/media?tab=snapshots";
    let get = async |headers| {
        let reply = htmx(&lab.router, Method::GET, uri, Some(&cookie), headers, "").await;
        assert_eq!(reply.status, StatusCode::OK);
        assert!(reply.body.contains(">tank/media</h1>"));
        let has = |part: &str| reply.body.contains(part);
        (
            has("<!doctype html>"),
            has(r#"id="tasks""#),
            has(r#"id="tree""#),
        )
    };
    assert_eq!(get(&[]).await, (true, true, true));
    assert_eq!(get(WORKSPACE).await, (false, false, true));
    assert_eq!(get(DIALOG).await, (false, false, false));
    // Back rebuilds the workspace from a full page; unknown targets get one too.
    let restore = &[WORKSPACE, RESTORE].concat();
    assert_eq!(get(restore).await, (true, true, true));
    let unknown = &[("hx-request", "true"), ("hx-target", "elsewhere")];
    assert_eq!(get(unknown).await, (true, true, true));
}

#[tokio::test]
async fn a_dialog_reads_the_whole_host_only_for_what_it_shows() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let form = "dataset=tank/media&name=films&preset=general";
    let read = async |headers, body: &str| {
        let whole = |query: &&Query| **query == Query::PoolStatus;
        let calls = || lab.recorder.calls().iter().filter(whole).count();
        let before = calls();
        let uri = match body.starts_with("plan=") {
            true => "/changes/apply",
            false => "/changes/create",
        };
        let method = Method::POST;
        let reply = htmx(&lab.router, method, uri, Some(&cookie), headers, body).await;
        (calls() - before, reply.body)
    };
    // The first one finds nothing yet.
    let (_, review) = read(DIALOG, form).await;
    let plan = format!("plan={}", plan_id(&review));
    let (readings, done) = read(DIALOG, &plan).await;
    assert!(done.contains(r#"data-step="result""#), "{done}");
    assert_eq!(readings, 0);
    // A page shows the tree, so it never comes from before the change.
    let (readings, _) = read(&[], form).await;
    assert_eq!(readings, 1);
}

#[tokio::test]
async fn what_could_not_be_read_is_unknown_and_never_absent() {
    let lab = lab();
    for query in [
        Query::TaskStatus,
        Query::DatasetProperties,
        Query::Dependencies("tank/media".into()),
    ] {
        let failed = Run::Error(ReadError::TimedOut);
        lab.recorder.replace(query, failed);
    }
    let cookie = session(&lab.router).await;
    for (uri, unknown, absent) in [
        ("/", r#"data-field="scan" class="">unknown<"#, "on record"),
        ("/pools/tank", r#"<dd class="">unknown</dd>"#, "on record"),
        ("/tasks", ">Status unknown<", "Nothing running"),
        (
            "/datasets/tank/media",
            "Whether this dataset is encrypted could not be read.",
            "is not encrypted",
        ),
        // The page still shows what the inventory says.
        (
            "/datasets/tank/media",
            "Could not read dataset properties",
            "No inventory",
        ),
    ] {
        let (_, page) = text(&lab.router, uri, Some(&cookie)).await;
        assert!(page.contains(unknown), "{uri}: {page}");
        assert!(!page.contains(absent), "{uri}: {absent}");
    }
}

#[tokio::test]
async fn an_ended_session_never_puts_the_sign_in_page_into_a_fragment() {
    let lab = lab();
    let uri = "/datasets/tank/media";
    let get = async |headers| htmx(&lab.router, Method::GET, uri, None, headers, "").await;
    let page = get(&[]).await;
    assert_eq!(page.status, StatusCode::SEE_OTHER);
    assert_eq!(page.headers[header::LOCATION], "/login");
    // HTMX leaves the page for the sign-in form instead of swapping it in.
    let workspace = get(WORKSPACE).await;
    assert_eq!(workspace.status, StatusCode::UNAUTHORIZED);
    assert_eq!(workspace.headers["hx-redirect"], "/login");
    let restored = get(RESTORE).await;
    assert_eq!(restored.status, StatusCode::UNAUTHORIZED);
    assert!(!restored.headers.contains_key(header::LOCATION));

    let form = "dataset=tank/media&name=films&preset=general";
    for (uri, body) in [("/changes/create", form), ("/changes/apply", "plan=x")] {
        for (headers, full) in [(&[][..], true), (DIALOG, false)] {
            let reply = htmx(&lab.router, Method::POST, uri, None, headers, body).await;
            assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
            assert_eq!(reason(&reply.body), "signed_out");
            assert!(reply.body.contains(r#"href="/login""#));
            assert!(!reply.body.contains(r#"type="password""#));
            assert_eq!(reply.body.contains("<!doctype html>"), full, "{uri}");
        }
    }
    assert!(lab.recorder.calls().is_empty() && lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_dialog_request_passes_the_same_checks_as_a_page() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let foreign = &[DIALOG, &[("origin", "http://evil.example")]].concat();
    let form = "dataset=tank/media&name=films&preset=general";
    let post = async |uri, headers, body| {
        htmx(&lab.router, Method::POST, uri, Some(&cookie), headers, body).await
    };
    let refused = post("/changes/create", foreign, form).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let outside = post(
        "/changes/create",
        DIALOG,
        "dataset=tank&name=films&preset=general",
    )
    .await;
    assert!(outside.body.contains("only in tank/media"));
    assert!(!outside.body.contains(r#"name="plan""#));

    let review = post("/changes/create", DIALOG, form).await;
    assert_eq!(review.status, StatusCode::OK, "{}", review.body);
    assert!(!review.body.contains("<html"));
    assert!(review.body.contains(r#"data-step="review""#));
    let plan = format!("plan={}", plan_id(&review.body));
    let foreign = post("/changes/apply", foreign, &plan).await;
    assert_eq!(foreign.status, StatusCode::FORBIDDEN);
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn the_creation_form_keeps_entered_values_without_scripts() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let get = async |query: &str| {
        let uri = format!("/changes/create?dataset=tank/media{query}");
        text(&lab.router, &uri, Some(&cookie)).await
    };
    let (status, form) = get("").await;
    assert_eq!(status, StatusCode::OK, "{form}");
    for id in ["general", "media", "documents", "backups", "vm"] {
        assert!(form.contains(&format!(r#"data-preset="{id}""#)));
    }
    // Only the review names the version of a preset.
    assert!(form.contains("General") && !form.contains("General v1"));
    assert!(form.contains(r#"<option value="" selected>Inherit lz4</option>"#));

    // A preset replaces its predecessor's proposals, never the operator's own values.
    let chosen = "&name=films&preset=backups&compression=zstd&atime=on&recordsize=&choose=media";
    let (_, media) = get(chosen).await;
    for kept in [
        r#"value="films""#,
        r#"<option value="" selected>Inherit lz4</option>"#,
        r#"<option value="on" selected>on</option>"#,
        r#"value="1M""#,
        r#"name="preset" value="media""#,
    ] {
        assert!(media.contains(kept), "{kept}: {media}");
    }
    let (_, volume) = get("&choose=vm").await;
    assert!(volume.contains(r#"name="size""#) && !volume.contains(r#"name="encrypted""#));
    assert_eq!(get("&choose=other").await.0, StatusCode::BAD_REQUEST);
    let outside = text(&lab.router, "/changes/create?dataset=tank", Some(&cookie)).await;
    assert_eq!(outside.0, StatusCode::SERVICE_UNAVAILABLE);

    // A refusal returns the form with the values and the reason, but no plan.
    let taken = "dataset=tank/media&name=photos&preset=general&quota=1073741824&encrypted=on";
    let (status, page) = lab.post("/changes/create", Some(&cookie), taken).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("Already exists: tank/media/photos"));
    assert!(page.contains(r#"value="photos""#) && page.contains(r#"value="1G""#));
    assert!(page.contains("checked") && !page.contains(r#"name="plan""#));

    // The review leads back to the same values.
    let good = taken.replace("name=photos", "name=films");
    let (status, review) = lab.post("/changes/create", Some(&cookie), &good).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    for (name, value) in [
        ("name", "films"),
        ("quota", "1073741824"),
        ("encrypted", "on"),
    ] {
        assert!(review.contains(&format!(r#"name="{name}" value="{value}""#)));
    }
    assert!(lab.root.commands().is_empty());
}

const CREATE: &str = "dataset=demo-media/projects&name=notes&preset=documents&compression=zstd";

#[tokio::test]
async fn a_reviewed_creation_reaches_the_nas_once() {
    let site = Site::open().await;
    let created = "/datasets/demo-media/projects/notes";
    let send = async |uri, body: &str| site.post(uri, body).await;
    assert_eq!(site.get(created).await.0, StatusCode::NOT_FOUND);
    let (status, review) = send("/changes/create", CREATE).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert!(review.contains("zfs create -o compression=zstd -- demo-media/projects/notes"));
    // A review alone changes nothing, and Apply works once.
    assert_eq!(site.get(created).await.0, StatusCode::NOT_FOUND);
    let plan = format!("plan={}", plan_id(&review));
    let (status, result) = send("/changes/apply", &plan).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result.contains("read the result back"));
    assert_eq!(send("/changes/apply", &plan).await.0, StatusCode::GONE);
    let (status, page) = site.get(created).await;
    assert_eq!(status, StatusCode::OK);
    let row = page.split(r#"data-property="compression""#).nth(1).unwrap();
    assert!(row.split("</tr>").next().unwrap().contains("Local"));
}

#[tokio::test]
async fn every_action_reaches_the_nas_through_the_helper() {
    let site = Site::open().await;
    let photos = "/datasets/demo-media/photos";
    let vault = "/datasets/demo-media/vault";
    for (form, body, apply, page, shown) in [
        (
            "snapshot",
            "dataset=demo-media/photos&name=now&recursive=on",
            "",
            "/datasets/demo-media/photos/raw?tab=snapshots",
            "demo-media/photos/raw@now",
        ),
        (
            "property",
            "dataset=demo-media/photos&property=atime&action=set&value=on",
            "",
            photos,
            "Local",
        ),
        (
            "clone",
            "snapshot=demo-media/photos@daily&target=demo-media/check",
            "",
            "/datasets/demo-media/check",
            "demo-media/photos@daily",
        ),
        (
            "key",
            "dataset=demo-media/vault&action=unload",
            "",
            vault,
            "Locked",
        ),
        (
            "key",
            "dataset=demo-media/vault&action=load",
            "&passphrase=example-words",
            vault,
            "Mounted",
        ),
        (
            "destructive",
            "action=rollback&name=demo-media/homes/sam@daily-2026-12-17",
            "&confirm=demo-media/homes/sam@daily-2026-12-17",
            "/datasets/demo-media/homes/sam?tab=snapshots",
            "daily-2026-12-17",
        ),
        (
            "destructive",
            "action=destroy_dataset&name=demo-media/downloads",
            "&confirm=demo-media/downloads",
            "/datasets/demo-media/downloads",
            "is not in the current reading",
        ),
    ] {
        let uri = format!("/changes/{form}");
        let (status, review) = site.post(&uri, body).await;
        assert_eq!(status, StatusCode::OK, "{body}: {review}");
        let apply = format!("plan={}{apply}", plan_id(&review));
        let (status, result) = site.post("/changes/apply", &apply).await;
        assert_eq!(status, StatusCode::OK, "{body}: {result}");
        assert!(!result.contains("example-words"));
        let (_, after) = site.get(page).await;
        assert!(after.contains(shown), "{body}: {after}");
    }
    let (_, sam) = site
        .get("/datasets/demo-media/homes/sam?tab=snapshots")
        .await;
    assert!(!sam.contains("daily-2026-12-18"));
}

#[tokio::test]
async fn the_typed_name_and_the_grant_limit_every_change() {
    let site = Site::open().await;
    let send = async |uri, body: &str| site.post(uri, body).await;
    let destroy = "action=destroy_dataset&name=demo-media/downloads";
    let (_, review) = send("/changes/destructive", destroy).await;
    let wrong = format!("plan={}&confirm=demo-media", plan_id(&review));
    let (_, again) = send("/changes/apply", &wrong).await;
    assert_eq!(reason(&again), "name_mismatch");
    let downloads = "/datasets/demo-media/downloads";
    assert_eq!(site.get(downloads).await.0, StatusCode::OK);

    let foreign = Some("http://evil.example");
    let (status, _) = post(
        &site.router,
        "/changes/create",
        Some(&site.cookie),
        CREATE,
        foreign,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (uri, body) in [
        ("/changes/snapshot", "dataset=demo-backup&name=now"),
        (
            "/changes/property",
            "dataset=demo-backup/replica&property=atime&action=set&value=off",
        ),
        (
            "/changes/destructive",
            "action=destroy_dataset&name=demo-media",
        ),
        (
            "/changes/create",
            "dataset=demo-backup&name=a&preset=general",
        ),
        (
            "/changes/create",
            "dataset=demo-media/private&name=a&preset=general",
        ),
    ] {
        let (status, page) = send(uri, body).await;
        assert!(!status.is_success(), "{body}: {status}");
        assert!(!page.contains(r#"name="plan""#), "{body}");
    }
}

#[tokio::test]
async fn unavailable_actions_stay_visible_with_their_reason() {
    let site = Site::open().await;
    for (dataset, all, count, why) in [
        (
            "demo-backup/replica",
            6,
            6,
            "allows changes only in demo-media",
        ),
        ("demo-media/vm", 5, 2, "A volume cannot have children."),
        ("demo-media/private", 5, 1, "Load the encryption key first."),
        ("demo-media/photos", 6, 1, "This dataset is not encrypted."),
        ("demo-media", 6, 2, "It cannot be destroyed."),
    ] {
        let (_, page) = site.get(&format!("/datasets/{dataset}")).await;
        let unavailable = page.matches(r#"data-available="false""#).count();
        assert_eq!(unavailable, count, "{dataset}");
        assert_eq!(page.matches("data-action=").count(), all, "{dataset}");
        assert!(page.contains(why), "{dataset}: {why}");
    }
}

#[tokio::test]
async fn every_tab_has_its_own_address() {
    let site = Site::open().await;
    let base = "/datasets/demo-media/photos";
    for (query, current) in [("", "Overview"), ("?tab=snapshots", "Snapshots")] {
        let (status, page) = site.get(&format!("{base}{query}")).await;
        assert_eq!(status, StatusCode::OK);
        let page = page.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(page.contains(&format!(
            r#"href="{base}{query}" aria-current="page" id="tab:{current}""#
        )));
        assert!(page.contains(r#"aria-current="page" id="tree:/datasets/demo-media/photos""#));
    }
    let (status, _) = site.get(&format!("{base}?tab=other")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The part of `page` between the first `from` and the next `to`.
fn between<'a>(page: &'a str, from: &str, to: &str) -> &'a str {
    let rest = page.split(from).nth(1).unwrap_or_default();
    rest.split(to).next().unwrap_or_default()
}

#[tokio::test]
async fn tasks_and_events_are_one_list_without_repetitions() {
    let site = Site::open().await;
    let rows = |page: &str, start: &str| -> Vec<String> {
        let body = between(page, start, "</table>");
        let rows = body.split("<tr").skip(2);
        let named = |row: &str| {
            let state = row
                .contains("data-task")
                .then(|| between(row, "data-state=\"", "\""));
            let class = between(row, "class=scrub_", "<").trim();
            state.unwrap_or(class).to_owned()
        };
        rows.map(named).collect()
    };
    let (_, list) = site.get("/tasks").await;
    assert_eq!(rows(&list, "id=\"task-list\""), ["running", "completed"]);
    assert_eq!(
        between(&list, "id=\"panel-journal\" role=\"status\">", "<"),
        ""
    );
    // The start and end of both scrubs and the start of their unit are left out.
    let all = [
        "running",
        "resume",
        "paused",
        "completed",
        "finish",
        "start",
    ];
    for query in ["read", "last"] {
        let (_, list) = site.get(&format!("/tasks?events={query}")).await;
        assert_eq!(rows(&list, "id=\"task-list\""), all, "{query}");
        assert!(list.contains("Events of the journal, read <time"));
    }
    let (_, page) = site.get("/history").await;
    assert_eq!(rows(&page, "id=\"history-list\""), all);
    assert!(page.contains(r#"id="task-list:scrub.pause:"#), "{page}");
    assert!(page.contains(r#"id="history-list:scrub.pause:"#));
    let (status, _) = site.get("/tasks?events=all").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_property_form_starts_from_the_current_value_and_keeps_entries() {
    let site = Site::open().await;
    let form = "/changes/property?dataset=demo-media/photos";
    let (status, page) = site.get(&format!("{form}&property=compression")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("lz4 (Inherited from demo-media)"), "{page}");
    assert!(page.contains("Inherit lz4 from demo-media"));
    let ways = page.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(between(&ways, r#"value="inherit""#, "/>").contains("checked"));
    assert!(!between(&ways, r#"value="set""#, "/>").contains("checked"));
    // It is about one property; the form without one offers all of them.
    assert!(!page.contains("No change, "), "{page}");
    let (_, all) = site.get(form).await;
    assert_eq!(all.matches("No change, ").count(), 8, "{all}");
    assert!(!all.contains(r#"name="action""#));

    // A refusal keeps every entry, names the property and offers no plan.
    let wrong =
        "dataset=demo-media/photos&property=atime&action=set&value=on&quota=12X&compression=zstd";
    let (status, page) = site.post("/changes/property", wrong).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(reason(&page), "invalid");
    assert!(page.contains("not a supported value for quota"));
    assert!(page.contains(r#"value="12X""#));
    assert!(page.contains(r#"<option value="zstd" selected>"#));
    assert!(!page.contains(r#"name="plan""#));
    for twice in [
        "dataset=demo-media/photos&property=atime&action=set&value=on&atime=off",
        "dataset=demo-media/photos&action=set&value=on",
    ] {
        let (status, _) = site.post("/changes/property", twice).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{twice}");
    }
    let outside = "/changes/property?dataset=demo-backup/replica";
    assert_eq!(site.get(outside).await.0, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn the_property_form_names_its_commands_before_the_review() {
    let site = Site::open().await;
    let photos = "dataset=demo-media/photos&property=compression&action";
    for (body, commands) in [
        (
            "dataset=a/my data&property=atime&action=reset&quota=<1&sync=inherit",
            "<code>/usr/sbin/zfs inherit -r -- atime &#39;a/my data&#39;\n\
             /usr/sbin/zfs inherit -- sync &#39;a/my data&#39;\n\
             /usr/sbin/zfs set -- &#39;quota=&#60;1&#39; &#39;a/my data&#39;</code>",
        ),
        // Nothing to set yet.
        ("dataset=demo-media&property=quota&action=set&value=", ""),
        (
            &format!("{photos}=set&value=zstd&existing=on"),
            "<code>/usr/sbin/zfs set -- compression=zstd demo-media/photos\n\
             /usr/sbin/zfs rewrite -r -x /srv/media/photos</code>",
        ),
        // Copying the files takes the place of the change.
        (
            "dataset=demo-media/photos&property=recordsize&action=set&value=1M&existing=on",
            "",
        ),
    ] {
        let (status, page) = site.post("/changes/property/commands", body).await;
        assert_eq!((status, page.trim()), (StatusCode::OK, commands), "{body}");
    }
    let uri = "/changes/property/commands";
    let (status, _) = post(&site.router, uri, None, photos, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn several_properties_take_one_review_and_stop_at_the_first_failure() {
    let site = Site::open().await;
    let review = async |body: &str| site.post("/changes/property", body).await;
    let good = "dataset=demo-media/photos&property=atime&action=set&value=on&compression=zstd&recordsize=1M&quota=";
    let (status, page) = review(good).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Review: change atime, compression and recordsize on demo-media/photos"));
    let commands = between(&page, "<pre data-command>", "</pre>");
    assert_eq!(
        commands.lines().collect::<Vec<_>>(),
        [
            "/usr/sbin/zfs set -- atime=on demo-media/photos",
            "/usr/sbin/zfs set -- compression=zstd demo-media/photos",
            "/usr/sbin/zfs set -- recordsize=1048576 demo-media/photos",
        ]
    );
    // The review leads back to every choice.
    for (name, value) in [
        ("property", "atime"),
        ("value", "on"),
        ("compression", "zstd"),
    ] {
        assert!(
            page.contains(&format!(r#"name="{name}" value="{value}""#)),
            "{name}"
        );
    }
    let (status, result) = site
        .post("/changes/apply", &format!("plan={}", plan_id(&page)))
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result.contains("ran each command"));
    assert!(result.contains("compression of demo-media/photos: zstd (Local)"));

    // What is already in effect is left out; nothing left is a refusal.
    let (_, page) = review(good.replace("value=on", "value=off").as_str()).await;
    assert!(
        page.contains("Review: set atime=off on demo-media/photos"),
        "{page}"
    );
    let (status, page) = review(good).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("already has this value"));

    // The second of three commands fails; what follows is not tried.
    let partial =
        "dataset=demo-media/photos&property=atime&action=set&value=off&quota=2T&reservation=1M";
    let (_, page) = review(partial).await;
    site.fail("set -- quota=");
    let (status, result) = site
        .post("/changes/apply", &format!("plan={}", plan_id(&page)))
        .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{result}");
    assert_eq!(reason(&result), "command_failed");
    assert!(result.contains(r#"data-step="result""#));
    assert!(result.contains("Changed: atime. quota failed:"), "{result}");
    assert!(result.contains("Not tried: reservation."));
    assert!(!result.contains("Nothing ran"));
    // The task list keeps both results with the account, also for scripts.
    let (_, tasks) = site.get("/api/v1/tasks").await;
    let tasks: serde_json::Value = serde_json::from_str(&tasks).unwrap();
    let operations = tasks["operations"].as_array().unwrap();
    let outcomes: Vec<_> = operations.iter().map(|o| &o["outcome"]).collect();
    assert_eq!(outcomes, ["completed", "failed"]);
    let failed = &operations[1];
    assert_eq!(
        (&failed["account"], &failed["target"]),
        (&"alice".into(), &"demo-media/photos".into())
    );
    assert!(
        failed["note"]
            .as_str()
            .unwrap()
            .starts_with("Changed: atime.")
    );
    let (_, after) = site.get("/datasets/demo-media/photos").await;
    let panel = between(&after, r#"id="task-list""#, "</table>");
    assert!(panel.contains(">Change atime, compression and recordsize<"));
    assert!(panel.contains(r#"class="bad""#));
    let row = |name: &str| between(&after, &format!(r#"data-property="{name}""#), "</tr>");
    assert!(row("atime").contains("off") && row("atime").contains("Local"));
    assert!(row("reservation").contains("none"));
}

#[tokio::test]
async fn a_quota_below_the_used_space_is_refused_in_the_form() {
    let site = Site::open().await;
    let used = zino_core::dataset::list(site.nas.run(Query::DatasetList).await.capture()).unwrap()
        ["demo-media/photos"]
        .used_bytes;
    let review = async |form: &str| {
        let form = format!("dataset=demo-media/photos&property={form}");
        site.post("/changes/property", &form).await
    };
    let below = used - 1;
    for (form, problem) in [
        (
            format!("quota&action=set&value={below}"),
            " 1.0 TiB is already used.",
        ),
        (
            format!("atime&action=set&value=on&quota={below}"),
            " quota: 1.0 TiB is already used.",
        ),
    ] {
        let (status, page) = review(&form).await;
        assert_eq!(status, StatusCode::CONFLICT, "{page}");
        assert!(page.contains(problem) && page.contains(&format!(r#"value="{below}""#)));
        assert!(!page.contains(r#"name="plan""#));
    }
    // OpenZFS takes the used space itself, no limit, and any quota for users.
    for form in [
        format!("quota&action=set&value={used}"),
        "quota&action=set&value=none".into(),
        "defaultuserquota&action=set&value=1M".into(),
    ] {
        let (status, page) = review(&form).await;
        assert_eq!(status, StatusCode::OK, "{form}: {page}");
    }
    // The used space can grow until Apply; then the reason is the same.
    let (_, page) = review(&format!("quota&action=set&value={used}")).await;
    assert!(site.nas.by_hand("create -- demo-media/photos/new"));
    let plan = format!("plan={}", plan_id(&page));
    let (_, result) = site.post("/changes/apply", &plan).await;
    assert_eq!(reason(&result), "changed", "{result}");
}

#[tokio::test]
async fn a_snapshot_has_its_own_page_with_what_it_allows() {
    let site = Site::open().await;
    let (status, page) = site.get("/snapshots/demo-media/photos@daily").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    for form in [
        "compare",
        "restore",
        "clone",
        "rollback",
        "destroy-snapshot",
    ] {
        assert!(page.contains(&format!(r#"data-form="{form}""#)), "{form}");
    }
    let (_, locked) = site.get("/datasets/demo-media/photos?tab=snapshots").await;
    assert!(locked.contains(r#"href="/snapshots/demo-media/photos%40daily""#));
    let (status, _) = site.get("/snapshots/demo-media/photos@missing").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A taken name returns to the form with the reason.
    let taken = "dataset=demo-media/photos&name=daily";
    let (status, page) = site.post("/changes/snapshot", taken).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("Already exists") && page.contains(r#"value="daily""#));
}

#[tokio::test]
async fn the_pool_page_lists_every_device_with_its_role_and_kind() {
    let site = Site::open().await;
    let (status, page) = site.get("/pools/demo-media").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let row = |name: &str| between(&page, &format!(r#"<tr data-vdev="{name}">"#), "</tr>");
    for (name, role, state) in [
        ("mirror-0", "Data", "ONLINE"),
        ("nvme0n1", "Log", "ONLINE"),
        ("nvme1n1", "Cache", "ONLINE"),
        ("sdg", "Spare", "AVAIL"),
    ] {
        for text in [role, state] {
            assert!(row(name).contains(text), "{name}: {text}: {}", row(name));
        }
    }
    // The symbols name the kind.
    assert!(row("sda").contains("HDD 3.5 in") && row("nvme0n1").contains("NVMe SSD"));
    assert!(row("mirror-0").contains("1 disk may fail"));
    // The group above already has the role.
    assert!(!row("sda").contains("Data"));
    assert!(row("sda").contains("3.6 TiB") && row("sda").contains("0 / 0 / 0"));
    // A spare counts no errors, so the page claims nothing about them.
    assert!(!row("sdg").contains(" / "));
    let (_, backup) = site.get("/pools/demo-backup").await;
    assert!(backup.contains("0 / 0 / 214") && backup.contains("sdf is FAULTED."));
    assert!(backup.contains("mirror-0 has no redundancy left"));
    // A grid of symbols helps only with many disks.
    assert!(!page.contains(r#"class="groups""#));
}

#[tokio::test]
async fn long_device_names_are_short_only_on_the_page() {
    let site = Site::with(Nas::with_drives()).await;
    let (_, page) = site.get("/pools/ids").await;
    let row = |name: &str| between(&page, &format!(r#"<tr data-vdev="{name}">"#), "</tr>");
    let missing = "ata-WDC_WD40EFRX-68N32N0_WD-WCC7K4EF5GH6";
    for (name, shown) in [
        ("ata-WDC_WD40EFRX-68N32N0_WD-WCC7K1AB2CD3", ">sdax</a"),
        (missing, ">WD-WCC7K4EF5GH6</a"),
        // One drive holds both.
        (
            "nvme-Samsung_SSD_980_PRO_250GB_S5GZNX0R123456A-part1",
            ">nvme2n1-part1</a",
        ),
        (
            "nvme-Samsung_SSD_980_PRO_250GB_S5GZNX0R123456A-part2",
            ">nvme2n1-part2</a",
        ),
    ] {
        assert!(row(name).contains(shown), "{name}: {}", row(name));
        assert!(row(name).contains(&format!(r#"title="{name}""#)));
    }
    assert!(row(missing).contains("/pools/ids/disks/3101"));

    let (_, disk) = site.get("/pools/ids/disks/3101").await;
    assert!(between(&disk, "<h1", "</h1>").contains("WD-WCC7K4EF5GH6"));
    assert!(between(&disk, "<p data-full-name>", "</p>").contains(missing));
    let (_, plain) = site.get("/pools/demo-media/disks/3001").await;
    assert!(!plain.contains("data-full-name"));
    // The dashboard uses the names of the pool page.
    let (_, dashboard) = site.get("/").await;
    assert!(dashboard.contains("WD-WCC7K4EF5GH6 is UNAVAIL."));
    assert!(dashboard.contains("ZL2200140 is FAULTED"), "{dashboard}");
}

#[tokio::test]
async fn only_groups_with_trouble_start_open_in_a_large_pool() {
    let site = Site::with(Nas::with_drives()).await;
    let (_, page) = site.get("/pools/rack").await;
    let open = |page: &str, name: &str| {
        let row = between(page, &format!(r#"<tr data-vdev="{name}">"#), "</tr>");
        between(row, r#"data-fold=""#, "\"").to_owned()
    };
    assert_eq!(open(&page, "raidz2-3"), "true");
    for healthy in ["raidz2-0", "raidz2-7", "mirror-8"] {
        assert_eq!(open(&page, healthy), "false", "{healthy}");
    }
    assert!(page.contains("6 disks"));
    let groups = between(&page, r#"class="groups""#, "<table");
    assert!(groups.contains("FAULTED") && groups.contains("Special"));
    let (_, small) = site.get("/pools/demo-media").await;
    assert_eq!(open(&small, "mirror-0"), "true");
}

#[tokio::test]
async fn an_apply_finishes_without_its_browser() {
    let site = Site::open().await;
    let change = "dataset=demo-media/photos&property=atime&action=set&value=on&compression=zstd";
    let (_, page) = site.post("/changes/property", change).await;
    let plan = format!("plan={}", plan_id(&page));
    tokio::select! {
        biased;
        _ = site.post("/changes/apply", &plan) => panic!("answered at once"),
        () = tokio::task::yield_now() => {}
    }
    // Both commands ran, and the task list knows it.
    let mut last = String::new();
    for _ in 0..100 {
        (_, last) = site.get("/api/v1/tasks").await;
        if last.contains(r#""outcome":"completed""#) {
            let (_, after) = site.get("/datasets/demo-media/photos").await;
            let row = |name: &str| between(&after, &format!(r#"data-property="{name}""#), "</tr>");
            assert!(row("atime").contains("Local") && row("compression").contains("zstd"));
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("{last}");
}

#[tokio::test]
async fn the_property_form_changes_only_what_the_operator_chose() {
    let site = Site::open().await;
    let review = async |body: &str| {
        let body = format!("dataset=demo-media/library&{body}");
        site.post("/changes/property", &body).await
    };
    // The quota row was opened and left as it was.
    let (_, page) = review("property=quota&action=set&value=none&compression=zstd").await;
    assert!(
        page.contains("Review: set compression=zstd on demo-media/library"),
        "{page}"
    );

    // The heading is for reading, the command stays exact.
    let (_, page) = review("property=reservation&action=set&value=500G").await;
    assert!(page.contains("Review: set reservation=500G on demo-media/library"));
    assert!(page.contains("zfs set -- reservation=536870912000 demo-media/library"));

    // Without scripts a value can be picked while Inherit stays selected.
    let (status, page) = review("property=atime&action=inherit&value=on&compression=zstd").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{page}");
    assert!(page.contains("did not select Set"));
    let words = page.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(words.contains(r#"<option value="on" selected"#), "{words}");

    // The first of several commands fails: the result names it and the rest.
    let (_, page) = review("property=quota&action=set&value=4T&reservation=1M").await;
    site.fail("set -- quota=");
    let (_, result) = site
        .post("/changes/apply", &format!("plan={}", plan_id(&page)))
        .await;
    assert!(
        result.contains("quota failed:") && result.contains("Not tried: reservation."),
        "{result}"
    );
    assert!(!result.contains("Changed:"));
}

#[tokio::test]
async fn several_snapshots_are_destroyed_after_one_review() {
    let site = Site::open().await;
    let dataset = "demo-media/projects/website";
    let tab = format!("/datasets/{dataset}?tab=snapshots");
    let (_, page) = site.get(&tab).await;
    let names: Vec<_> = page
        .split(r#"name="snapshot""#)
        .skip(1)
        .map(|rest| between(rest, "value=\"", "\"").to_owned())
        .collect();
    assert!(names.len() > 2, "{page}");
    let picked = format!(
        "dataset={dataset}&snapshot={}&snapshot={}",
        names[0], names[1]
    );
    let (_, page) = site.post("/changes/destroy-snapshots", &picked).await;
    let heading = format!("destroy 2 snapshots of {dataset}");
    assert!(page.contains(&format!("Review: {heading}")), "{page}");
    assert!(page.contains("Estimated space reclaimed:"));
    let apply = format!("plan={}&confirm=", plan_id(&page));
    let (_, page) = site
        .post("/changes/apply", &format!("{apply}{dataset}"))
        .await;
    assert!(page.contains(&format!("Done: {heading}")), "{page}");
    let (_, page) = site.get(&tab).await;
    let left = |name: &str| page.contains(&format!(r#"value="{name}""#));
    assert!(!left(&names[0]) && !left(&names[1]) && left(&names[2]));

    // A snapshot that went away meanwhile stops the review; zfs would skip it silently.
    let (status, page) = site.post("/changes/destroy-snapshots", &picked).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{page}");
    let none = format!("dataset={dataset}");
    let (_, page) = site.post("/changes/destroy-snapshots", &none).await;
    assert!(page.contains("Tick at least one snapshot."), "{page}");
    let odd = format!("{none}&snapshot=a%25b&snapshot=c");
    let (status, _) = site.post("/changes/destroy-snapshots", &odd).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn default_quotas_limit_users_and_groups_of_a_filesystem() {
    let site = Site::open().await;
    let page = async |name: &str| {
        let (_, page) = site.get(&format!("/datasets/{name}")).await;
        page.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    assert!(
        page("demo-media/homes")
            .await
            .contains(r#"data-property="defaultuserquota""#)
    );
    assert!(
        !page("demo-media/machines/build")
            .await
            .contains("defaultuserquota")
    );

    let change = "dataset=demo-media/homes&property=defaultuserquota&action=set&value=50G&defaultgroupquota=1T";
    let (_, review) = site.post("/changes/property", change).await;
    assert!(
        review.contains("except users with a quota of their own"),
        "{review}"
    );
    let plan = format!("plan={}", plan_id(&review));
    let (_, done) = site.post("/changes/apply", &plan).await;
    assert!(
        done.contains("Done: change defaultuserquota and defaultgroupquota"),
        "{done}"
    );
    let after = page("demo-media/homes").await;
    let row = between(&after, r#"data-property="defaultuserquota""#, "</tr>");
    assert!(row.contains("50.0 GiB"), "{row}");
    // Child datasets do not follow.
    let child = page("demo-media/homes/alex").await;
    let row = between(&child, r#"data-property="defaultuserquota""#, "</tr>");
    assert!(!row.contains("50.0 GiB"), "{row}");

    let clear = "dataset=demo-media/homes&property=defaultuserquota&action=set&value=none";
    let (_, review) = site.post("/changes/property", clear).await;
    let plan = format!("plan={}", plan_id(&review));
    let (_, done) = site.post("/changes/apply", &plan).await;
    assert!(done.contains("Done:"), "{done}");
    let inherit = "dataset=demo-media/homes&property=defaultgroupquota&action=inherit";
    let (status, _) = site.post("/changes/property", inherit).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_disk_page_shows_its_verdict_and_never_wakes_a_disk() {
    let site = Site::open().await;
    let (_, pool) = site.get("/pools/demo-media").await;
    assert!(pool.contains(r#"href="/pools/demo-media/disks/3001""#));
    let disk = async |guid: &str| {
        let (status, page) = site.get(&format!("/pools/demo-media/disks/{guid}")).await;
        assert_eq!(status, StatusCode::OK);
        page.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let aging = disk("3001").await;
    for part in [
        "8 sectors could not be read. Plan a replacement.",
        "serial number EXAMPLE1001",
        "31240 hours",
        "3.5 years",
        "144 hours of use ago",
        "36 (Min/Max 19/47)",
    ] {
        assert!(aging.contains(part), "{part}: {aging}");
    }
    let asleep = disk("3002").await;
    assert!(asleep.contains("Zino does not wake it"), "{asleep}");
    assert!(asleep.contains("ZFS reports no problems with this disk."));
    assert!(!asleep.contains(r#"data-section="health""#));
    let healthy = disk("3003").await;
    assert!(healthy.contains("No known problems."), "{healthy}");
    let nvme = disk("3010").await;
    assert!(
        nvme.contains("Media errors") && nvme.contains("163.7 TiB"),
        "{nvme}"
    );
    for gone in ["2001", "9999", "sda"] {
        let (status, _) = site.get(&format!("/pools/demo-media/disks/{gone}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{gone}");
    }
    // A faulted disk may have lost its name to another one, so nothing is read.
    let (_, faulted) = site.get("/pools/demo-backup/disks/3006").await;
    assert!(faulted.contains("Zino does not read it"), "{faulted}");
}

#[tokio::test]
async fn a_pool_review_leads_back_to_its_pool() {
    let site = Site::open().await;
    let (_, review) = site
        .post("/pools/demo-backup/maintenance", "op=scrub.start")
        .await;
    assert!(
        review.contains(r#"data-close href="/pools/demo-backup""#),
        "{review}"
    );
}

#[tokio::test]
async fn a_scrub_names_the_account_only_if_zino_started_it() {
    let site = Site::open().await;
    let (_, page) = site
        .post("/pools/demo-backup/maintenance", "op=scrub.start")
        .await;
    let (status, page) = site
        .post("/maintenance/apply", &format!("plan={}", plan_id(&page)))
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let (_, tasks) = site.get("/tasks").await;
    let rows: Vec<_> = tasks.split("data-task=").skip(1).collect();
    let row = |pool: &str| {
        let target = format!(r#"<td data-field="target">{pool}</td>"#);
        let native = |r: &&&str| r.starts_with("\"scrub-") && r.contains(&target);
        *rows.iter().find(native).expect(pool)
    };
    let own = row("demo-backup");
    assert!(
        own.contains(r#"<span data-field="origin">Zino</span>"#),
        "{own}"
    );
    assert!(
        own.contains(r#"<span data-field="actor">alice</span>"#),
        "{own}"
    );
    let foreign = row("demo-media");
    assert!(foreign.contains(r#"<span data-field="origin">External</span>"#));
    assert!(!foreign.contains("data-field=\"actor\""));
}

#[tokio::test]
async fn record_sizes_end_where_the_host_does() {
    let site = Site::open().await;
    let offered = async |uri: &str| {
        let (status, page) = site.get(uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {page}");
        ["8M", "16M", "32M"].map(|size| page.contains(&format!(r#"<option value="{size}""#)))
    };
    let edit = "/changes/property?property=recordsize&dataset=";
    assert_eq!(
        offered(&format!("{edit}demo-media/photos")).await,
        [true, true, false]
    );
    assert_eq!(
        offered("/changes/create?dataset=demo-media").await,
        [true, true, false]
    );
}

#[tokio::test]
async fn a_record_size_is_typed_and_a_wrong_one_names_its_neighbours() {
    let site = Site::open().await;
    let change = async |size: &str| {
        let form = "dataset=demo-media/photos&property=recordsize&action=set&value=";
        site.post("/changes/property", &format!("{form}{size}"))
            .await
    };
    let (status, review) = change("1m").await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert!(review.contains("recordsize=1048576 demo-media/photos"));
    let (status, page) = change("100K").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(page.contains("Nearest to 100K: 64K and 128K."), "{page}");
    assert!(page.contains(r#"value="100K""#), "{page}");
    // A preset replaces its own proposal, whatever its spelling, but no other value.
    let switch = async |size: &str| {
        let form = "/changes/create?dataset=demo-media&name=x&preset=media&choose=general";
        let (_, page) = site.get(&format!("{form}&recordsize={size}")).await;
        let field = page.split(r#"name="recordsize""#).nth(1).unwrap();
        between(field, "value=\"", "\"").to_owned()
    };
    assert_eq!(switch("1M").await, "");
    assert_eq!(switch("64K").await, "64K");
}

/// The value of a pool or disk in the temperatures of the API.
async fn celsius(site: &Site) -> serde_json::Value {
    let (status, body) = site.get("/api/v1/temperatures").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["celsius"].clone()
}

#[tokio::test]
async fn temperatures_follow_the_page_and_ask_each_disk_once() {
    let site = Site::open().await;
    assert_eq!(site.nas.smart_reads(), 0);
    let (_, first) = site.get("/").await;
    assert!(first.contains(r#"data-temperatures="true""#) && !first.contains("°C"));
    let known = celsius(&site).await;
    assert_eq!(known["demo-media"]["3001"], 38);
    // Asleep, and gone.
    assert!(known["demo-media"].get("3002").is_none());
    assert!(known["demo-backup"].get("3006").is_none());
    let reads = site.nas.smart_reads();
    // Seven disks and a spare of one pool, one of two in the other.
    assert_eq!(reads, 8);
    let row = |page: &str, name: &str| {
        between(page, &format!(r#"<tr data-vdev="{name}">"#), "</tr>").to_owned()
    };
    let (_, pool) = site.get("/pools/demo-media").await;
    assert!(pool.contains(r#"data-temperatures="false""#));
    assert!(row(&pool, "sda").contains("38 °C") && !row(&pool, "sdb").contains("°C"));
    assert!(pool.contains("36 to 44 °C"));
    assert!(pool.contains("1 spare ready"));
    assert!(pool.contains(r#"data-disks="nvme0n1 "#));
    let (_, dashboard) = site.get("/").await;
    assert!(dashboard.contains("36 to 44 °C"));
    celsius(&site).await;
    assert_eq!(site.nas.smart_reads(), reads);
}

#[tokio::test]
async fn a_pool_names_the_disks_that_smart_speaks_against() {
    let site = Site::open().await;
    let found = |page: &str, disk: &str| {
        let place = format!(r#"data-findings="demo-media/{disk}""#);
        !between(page, &place, ">").contains("hidden")
    };
    let (_, first) = site.get("/pools/demo-media").await;
    assert!(!found(&first, "3001"), "nobody asked the disk yet");
    let (_, body) = site.get("/api/v1/temperatures").await;
    let known: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(known["findings"]["demo-media"], json!(["3001"]));
    let (_, page) = site.get("/pools/demo-media").await;
    assert!(found(&page, "3001") && !found(&page, "3003"), "{page}");
}

#[tokio::test]
async fn temperatures_need_a_session_and_a_helper() {
    let site = Site::open().await;
    let (status, _) = text(&site.router, "/api/v1/temperatures", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // Here the helper is not running.
    let lab = lab();
    let cookie = session(&lab.router).await;
    for uri in ["/", "/pools/tank"] {
        let (_, page) = text(&lab.router, uri, Some(&cookie)).await;
        assert!(!page.contains("°C") && page.contains("data-celsius"));
    }
    let (_, body) = text(&lab.router, "/api/v1/temperatures", Some(&cookie)).await;
    assert!(body.contains(r#""tank":{}"#), "{body}");
}

#[tokio::test]
async fn a_disk_shows_the_temperatures_it_recorded() {
    let site = Site::open().await;
    let (_, disk) = site.get("/pools/demo-media/disks/3001").await;
    let record = between(&disk, r#"data-record=""#, "\"");
    assert_eq!(record.split(' ').count(), 144);
    assert_eq!(record.split(' ').filter(|value| *value == "-").count(), 6);
    assert!(disk.contains("33 to 40 °C in 3 days, recorded by the disk"));
    // Only this disk, and the reading counts for the pool page.
    assert!(disk.contains(r#"data-disks="sda""#));
    assert!(site.get("/pools/demo-media").await.1.contains("38 °C"));
    let (_, nvme) = site.get("/pools/demo-media/disks/3010").await;
    assert!(!nvme.contains("data-record"));
}

#[tokio::test]
async fn the_dashboard_says_how_many_disks_may_fail() {
    let site = Site::open().await;
    let (_, page) = site.get("/").await;
    let field = |pool: &str, name: &str| {
        let row = between(&page, &format!(r#"<tr data-pool="{pool}""#), "</tr>");
        let cell = between(row, &format!(r#"data-field="{name}""#), "</td>");
        cell.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    assert!(field("demo-media", "redundancy").contains("1 disk per mirror"));
    assert!(field("demo-media", "disks").contains("7 healthy"));
    assert_eq!(
        field("demo-backup", "redundancy"),
        r#"class="warn"> none left"#
    );
    assert!(field("demo-backup", "disks").contains("1 of 2 faulted"));
    let problem = between(&page, "data-problem", "</li>");
    assert!(
        problem.contains("mirror-0 has no redundancy left"),
        "{problem}"
    );
    // System, kernel and uptime come from the host that runs the test.
    let about = between(&page, "data-about>", "<");
    assert!(about.contains("OpenZFS "));
    let up = std::fs::read_to_string("/proc/uptime").unwrap();
    let days = up.split('.').next().unwrap().parse::<u64>().unwrap() / 86400;
    assert!(
        days == 0 || about.contains(&format!("up {days} day")),
        "{about}"
    );
}

#[tokio::test]
async fn a_rollback_names_the_children_that_stay_and_the_safer_ways() {
    let site = Site::open().await;
    assert!(site.nas.by_hand("snapshot -- demo-media/library@kept"));
    let form = "action=rollback&name=demo-media/library@kept";
    let (status, page) = site.post("/changes/destructive", form).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let children =
        "Not rolled back, because they are datasets of their own: demo-media/library/audiobooks, ";
    assert!(page.contains(children), "{page}");
    assert!(page.contains("restore single files or clone the snapshot instead"));
}

/// Each line of the list, without its markup.
fn attention(page: &str) -> Vec<String> {
    let lines = page.split("data-problem\n").skip(1);
    let text = |line: &str| {
        // Without the form that mutes it.
        let line = line.split("<details").next().unwrap();
        let line = line
            .split("</li>")
            .next()
            .unwrap()
            .replace("</strong>", ":");
        let parts = line.split('<').map(|part| part.rsplit('>').next().unwrap());
        let text = parts.collect::<String>();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    lines.map(text).collect()
}

#[tokio::test]
async fn the_dashboard_lists_what_needs_attention_with_a_link() {
    let site = Site::open().await;
    let bar = |page: &str| between(page, "id=\"panel-attention\"", "</a").to_owned();
    let (_, page) = site.get("/host").await;
    assert!(!bar(&page).contains("/#attention"), "nobody counted yet");
    let (_, page) = site.get("/").await;
    // A pool without redundancy left and a schedule that failed are errors.
    for (state, count) in [("error", 2), ("warning", 3)] {
        let listed = page.matches(&format!("data-severity=\"{state}\"")).count();
        assert_eq!(listed, count, "{state}");
    }
    let (_, other) = site.get("/shares").await;
    for page in [&page, &other] {
        let bar = bar(page);
        assert!(
            bar.contains("class=\"error\"") && bar.contains(">2 errors, 3 warnings"),
            "{bar}"
        );
    }
    assert_eq!(
        attention(&page),
        [
            "demo-backup is DEGRADED: sdf is FAULTED. mirror-0 has no redundancy left: one more failed disk loses the pool. Open pool",
            "demo-media/private is shared but not mounted: Clients can see and fill the directory where the dataset belongs. Open dataset",
            "Scrub of demo-usb: failed (Pool not imported): Damaged data stays unnoticed. Open schedules",
            "Snapshots of demo-media/old: Dataset missing: New snapshots may be missing. Open schedules",
            "5 parameters wait for a restart: Until then ZFS runs with other values than the saved ones: zfs_arc_max, zfs_prefetch_disable, zfs_txg_timeout, zio_taskq_read, zio_taskq_write. Open host",
        ]
    );
    // The page of a disk reads its SMART values; the dashboard knows them from there.
    site.get("/pools/demo-media/disks/3001").await;
    let (_, page) = site.get("/").await;
    let disk = "sda in demo-media has SMART findings";
    assert!(
        attention(&page).iter().any(|line| line.starts_with(disk)),
        "{page}"
    );
    assert!(page.contains("7 online, 1 with SMART findings"), "{page}");
    assert!(page.contains(r#"href="/pools/demo-media/disks/3001""#));
}

#[tokio::test]
async fn the_dashboard_says_what_it_could_not_read() {
    let site = Site::open().await;
    site.nas.silence(Query::Samba);
    let (_, page) = site.get("/").await;
    assert!(
        page.contains("Could not read the Samba configuration"),
        "{page}"
    );
    // The rest is still there.
    assert!(page.contains("demo-backup is DEGRADED"));
}

#[tokio::test]
async fn snapshots_say_how_old_and_how_large_they_are() {
    let site = Site::open().await;
    let tab = "/datasets/demo-media/photos?tab=snapshots";
    let (_, page) = site.get(tab).await;
    let row = between(&page, r#"value="daily""#, "</tr>");
    assert!(
        row.contains(" ago</span>") && row.contains("data-bytes="),
        "{row}"
    );
}
