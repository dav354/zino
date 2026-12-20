//! Maintenance previews and plans in `serve`, with a real helper socket and a fake root.

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use tower::ServiceExt;

use common::helper::{Fake, Scratch, own_uid};
use common::router::{HOST, Pam, session, text};
use common::{Recorder, guest, tank_stage};
use zfsui::helper::{self, Listen};
use zfsui::host::{Query, Run};
use zfsui::pam::Account;
use zfsui::session::{IDLE, LIFETIME};
use zfsui::web::{App, router};
use zfsui::zpool::ReadError;

/// `serve` reading `status`, and optionally a helper with its own fake root.
struct Lab {
    router: Router,
    recorder: Arc<Recorder>,
    root: Arc<Fake>,
    _scratch: Scratch,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Lab {
    async fn new(status: &str, helper: Option<bool>) -> Self {
        Self::with_command(status, helper, common::ok(b"")).await
    }

    async fn with_command(status: &str, helper: Option<bool>, command: Run) -> Self {
        let mut recorder = guest();
        recorder
            .replies
            .insert(Query::TaskStatus, tank_stage(status));
        let recorder = Arc::new(recorder);
        let account = Account {
            uid: 1000,
            name: "alice".into(),
        };
        let app = App::with_timeouts(recorder.clone(), Pam, account, 8080, IDLE, LIFETIME);
        let scratch = Scratch::new();
        let mut listen = scratch.listen(own_uid());
        let root = Arc::new(Fake {
            command,
            ..Fake::with(vec![tank_stage(status), tank_stage("scrub-paused")])
        });
        let mut stop = None;
        if let Some(read_only) = helper {
            listen.read_only = read_only;
            let listener = helper::bind(&listen).unwrap();
            let (tx, rx) = tokio::sync::oneshot::channel::<()>();
            let serving = root.clone();
            let socket = listen.socket.clone();
            tokio::spawn(async move {
                let listen = Listen { socket, ..listen };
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
            stop = Some(tx);
            app.enable_writes(scratch.listen(own_uid()).socket);
        } else {
            app.enable_writes(scratch.0.join("absent.sock"));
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

#[tokio::test]
async fn the_pool_page_offers_only_what_the_state_allows() {
    let lab = Lab::new("scrub-running", Some(false)).await;
    let cookie = session(&lab.router).await;
    let (status, page) = text(&lab.router, "/pools/tank", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    for label in ["Pause scrub", "Stop scrub", "Start TRIM"] {
        assert!(page.contains(&format!(">{label}</button>")), "{label}");
    }
    assert!(!page.contains(">Start scrub</button>"));
    assert!(page.contains(r#"action="/pools/tank/maintenance""#));
    assert!(page.contains("<li>Scrub: running</li>"));
    let row = page
        .split_once("data-task=\"")
        .unwrap()
        .1
        .split_once("</tr>")
        .unwrap()
        .0;
    assert!(row.contains(">Pause scrub</button>"));
    assert!(row.contains(">Stop scrub</button>"));
    assert!(!row.contains("TRIM"));
}

#[tokio::test]
async fn read_only_serve_has_no_controls_and_never_plans() {
    let mut recorder = guest();
    recorder
        .replies
        .insert(Query::TaskStatus, tank_stage("scrub-running"));
    let account = Account {
        uid: 1000,
        name: "alice".into(),
    };
    let app = App::with_timeouts(Arc::new(recorder), Pam, account, 8080, IDLE, LIFETIME);
    let router = router(app);
    let cookie = session(&router).await;
    let (_, page) = text(&router, "/pools/tank", Some(&cookie)).await;
    assert!(!page.contains("data-controls") && !page.contains("Maintenance"));
    let preview = post(
        &router,
        "/pools/tank/maintenance",
        Some(&cookie),
        "op=scrub.pause",
        None,
    )
    .await;
    assert_eq!(preview.0, StatusCode::FORBIDDEN);
    let apply = post(&router, "/maintenance/apply", Some(&cookie), "plan=x", None).await;
    assert_eq!(apply.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn anonymous_and_cross_origin_writes_are_refused_before_planning() {
    let lab = Lab::new("scrub-running", Some(false)).await;
    let (status, _) = lab
        .post("/pools/tank/maintenance", None, "op=scrub.pause")
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let cookie = session(&lab.router).await;
    let foreign = post(
        &lab.router,
        "/pools/tank/maintenance",
        Some(&cookie),
        "op=scrub.pause",
        Some("http://evil.example"),
    )
    .await;
    assert_eq!(foreign.0, StatusCode::FORBIDDEN);
    assert!(lab.root.commands().is_empty());
    assert!(lab.recorder.calls().is_empty());
}

#[tokio::test]
async fn preview_then_apply_runs_exactly_one_command() {
    let lab = Lab::new("scrub-running", Some(false)).await;
    let cookie = session(&lab.router).await;
    let (status, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.pause")
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("/usr/sbin/zpool scrub -p -- tank"));
    assert!(page.contains("Review: Pause scrub"));
    assert!(lab.root.commands().is_empty(), "a preview runs nothing");
    let plan = plan_id(&page);
    let body = format!("plan={plan}");
    let anonymous = lab.post("/maintenance/apply", None, &body).await;
    assert_eq!(anonymous.0, StatusCode::UNAUTHORIZED);
    let foreign = post(
        &lab.router,
        "/maintenance/apply",
        Some(&cookie),
        &body,
        Some("http://evil.example"),
    )
    .await;
    assert_eq!(foreign.0, StatusCode::FORBIDDEN);
    let (status, page) = lab.post("/maintenance/apply", Some(&cookie), &body).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Done: Pause scrub"));
    assert_eq!(lab.root.commands(), [["scrub", "-p", "--", "tank"]]);
    // The same plan again, e.g. from a second tab.
    let (status, page) = lab
        .post("/maintenance/apply", Some(&cookie), &format!("plan={plan}"))
        .await;
    assert_eq!(status, StatusCode::GONE);
    assert!(page.contains("already applied"));
    assert_eq!(lab.root.commands().len(), 1);
}

#[tokio::test]
async fn concurrent_submissions_take_the_plan_once() {
    let lab = Lab::new("scrub-running", Some(false)).await;
    let cookie = session(&lab.router).await;
    let (_, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.pause")
        .await;
    let body = format!("plan={}", plan_id(&page));
    let apply = || lab.post("/maintenance/apply", Some(&cookie), &body);
    let (a, b) = tokio::join!(apply(), apply());
    let mut codes = [a.0, b.0];
    codes.sort();
    assert_eq!(codes, [StatusCode::OK, StatusCode::GONE]);
    assert_eq!(lab.root.commands().len(), 1);
}

#[tokio::test]
async fn a_change_over_ssh_after_the_preview_stops_the_plan() {
    let lab = Lab::new("scrub-running", Some(false)).await;
    let cookie = session(&lab.router).await;
    let (_, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.pause")
        .await;
    let plan = plan_id(&page);
    lab.recorder
        .replace(Query::TaskStatus, tank_stage("scrub-paused"));
    let (status, page) = lab
        .post("/maintenance/apply", Some(&cookie), &format!("plan={plan}"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("changed after the preview"));
    assert!(page.contains("<li>Scrub: paused</li>"));
    assert!(page.contains("Preview again"));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn plans_expire_and_belong_to_their_session() {
    let lab = Lab::new("scrub-running", Some(false)).await;
    let alice = session(&lab.router).await;
    let other = session(&lab.router).await;
    let (_, page) = lab
        .post("/pools/tank/maintenance", Some(&alice), "op=scrub.stop")
        .await;
    let plan = plan_id(&page);
    let (status, _) = lab
        .post("/maintenance/apply", Some(&other), &format!("plan={plan}"))
        .await;
    assert_eq!(status, StatusCode::GONE, "another session cannot use it");
    // Nor discard it: the owner can still decide, but only for two minutes.
    tokio::time::pause();
    tokio::time::advance(zfsui::web::PLAN_LIFETIME + Duration::from_secs(1)).await;
    let (status, page) = lab
        .post("/maintenance/apply", Some(&alice), &format!("plan={plan}"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("older than two minutes"));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn invalid_or_disallowed_requests_get_no_plan() {
    let lab = Lab::new("scrub-running", Some(false)).await;
    let cookie = session(&lab.router).await;
    for (uri, body, expected) in [
        (
            "/pools/tank/maintenance",
            "op=zfs.destroy",
            StatusCode::BAD_REQUEST,
        ),
        (
            "/pools/-h/maintenance",
            "op=scrub.pause",
            StatusCode::BAD_REQUEST,
        ),
        (
            "/pools/archive2/maintenance",
            "op=scrub.pause",
            StatusCode::NOT_FOUND,
        ),
        (
            "/pools/tank/maintenance",
            "op=scrub.start",
            StatusCode::CONFLICT,
        ),
    ] {
        let (status, page) = lab.post(uri, Some(&cookie), body).await;
        assert_eq!(status, expected, "{uri} {body}");
        assert!(!page.contains(r#"name="plan""#), "{uri} {body}");
    }
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_missing_or_read_only_helper_is_explained() {
    let missing = Lab::new("scrub-running", None).await;
    let cookie = session(&missing.router).await;
    let (status, page) = missing
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.pause")
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(page.contains("sudo zfsui helper"));
    assert!(!page.contains(r#"name="plan""#));
    let (status, _) = text(&missing.router, "/pools/tank", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK, "reading still works");

    let read_only = Lab::new("scrub-running", Some(true)).await;
    let cookie = session(&read_only.router).await;
    let (status, page) = read_only
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.pause")
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(page.contains("--read-only"));
}

#[tokio::test]
async fn a_native_failure_shows_the_observed_state_without_success() {
    let lab = Lab::with_command(
        "scrub-running",
        Some(false),
        Run::Error(ReadError::CommandFailed),
    )
    .await;
    let cookie = session(&lab.router).await;
    let (_, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.stop")
        .await;
    let (status, page) = lab
        .post(
            "/maintenance/apply",
            Some(&cookie),
            &format!("plan={}", plan_id(&page)),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(page.contains("zpool reported a failure"));
    assert!(page.contains("Scrub: paused"));
    assert!(!page.contains("Done:"));
    assert_eq!(lab.root.commands().len(), 1);
}

#[tokio::test]
async fn a_disappearing_pool_blocks_apply() {
    let lab = Lab::new("scrub-running", Some(false)).await;
    let cookie = session(&lab.router).await;
    let (_, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.stop")
        .await;
    lab.recorder
        .replace(Query::TaskStatus, common::ok(common::EMPTY));
    let (status, page) = lab
        .post(
            "/maintenance/apply",
            Some(&cookie),
            &format!("plan={}", plan_id(&page)),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("no longer imported"));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_failed_root_reading_is_never_reported_as_done() {
    let lab = Lab::new("scrub-running", Some(false)).await;
    let cookie = session(&lab.router).await;
    let (_, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.stop")
        .await;
    let plan = plan_id(&page);
    // The helper's root reading fails after preview: it refuses without running.
    *lab.root.statuses.lock().unwrap() = vec![Run::Error(ReadError::Denied)];
    let (status, page) = lab
        .post("/maintenance/apply", Some(&cookie), &format!("plan={plan}"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("could not read the native state"));
    assert!(!page.contains("Done:"));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn work_under_a_replaced_pool_hides_the_controls() {
    let mut recorder = guest();
    // The task capture's tank has a different GUID than the inventory's tank.
    recorder
        .replies
        .insert(Query::TaskStatus, common::stage("scrub-running"));
    let account = Account {
        uid: 1000,
        name: "alice".into(),
    };
    let app = App::with_timeouts(Arc::new(recorder), Pam, account, 8080, IDLE, LIFETIME);
    app.enable_writes(std::path::PathBuf::from("/nonexistent/zfsui.sock"));
    let router = router(app);
    let cookie = session(&router).await;
    let (status, page) = text(&router, "/pools/tank", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !page.contains("data-controls"),
        "no controls for an inconsistent reading"
    );
}

#[tokio::test]
async fn the_terminal_shows_the_same_maintenance_preview_and_refusal() {
    let lab = Lab::new("scrub-running", Some(false)).await;
    let cookie = session(&lab.router).await;
    let run = |args: &'static [&'static str]| {
        let recorder = lab.recorder.clone();
        async move {
            let plan = zfsui::cli::Plan::parse(args).unwrap();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = zfsui::cli::plan(&*recorder, &plan, &mut out, &mut err)
                .await
                .unwrap();
            (
                code,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )
        }
    };
    let (_, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.pause")
        .await;
    assert!(page.contains("Review: Pause scrub"));
    let (code, out, err) = run(&["scrub", "pause", "tank"]).await;
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.starts_with("Review: Pause scrub\n"), "{out}");
    assert!(out.contains("\nObserved state\n  Scrub: running\n"));
    assert!(out.contains("  /usr/sbin/zpool scrub -p -- tank\n"));
    assert!(out.contains("`sudo zfsui helper`"));
    // Starting is not possible while a scrub runs: refused, state on stdout.
    let (status, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.start")
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let reason = "The current state does not allow this operation.";
    assert!(page.contains(reason));
    let (code, out, err) = run(&["scrub", "start", "tank"]).await;
    assert_eq!(code, zfsui::cli::REFUSED);
    assert!(err.contains(reason));
    assert!(out.contains("Scrub: running"));
    let (code, _, err) = run(&["scrub", "pause", "archive2"]).await;
    assert_eq!(code, zfsui::cli::REFUSED);
    assert!(err.contains("Pool archive2 is not imported."));
    assert!(lab.root.commands().is_empty());
}
