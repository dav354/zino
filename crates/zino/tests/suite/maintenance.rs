//! Maintenance previews and plans in `serve`, with a real helper socket and a fake root.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;

use crate::common::helper::Fake;
use crate::common::lab::Lab;
use crate::common::router::{Pam, plan_id, post, reason, session, text};
use crate::common::{self, guest, tank_stage};
use zino_core::native::NativeText;
use zino_core::query::{Query, Run};
use zino_core::zpool::ReadError;
use zino_helper::Listen;
use zino_system::accounts::Account;
use zino_web::session::{IDLE, LIFETIME};
use zino_web::web::{App, router};

/// `serve` reading `status`, and a helper over a fake root when `helper` is `Some(read_only)`.
fn start(status: &str, helper: Option<bool>) -> Lab {
    start_with(status, helper, common::ok(b""))
}

fn start_with(status: &str, helper: Option<bool>, command: Run) -> Lab {
    let mut recorder = guest();
    recorder
        .replies
        .insert(Query::TaskStatus, tank_stage(status));
    let root = Fake {
        command,
        ..Fake::with(vec![tank_stage(status), tank_stage("scrub-paused")])
    };
    Lab::start(recorder, root, |listen| {
        helper.map(|read_only| Listen {
            read_only,
            ..listen
        })
    })
}

#[tokio::test]
async fn the_pool_page_offers_only_what_the_state_allows() {
    let lab = start("scrub-running", Some(false));
    let cookie = session(&lab.router).await;
    let (status, page) = text(&lab.router, "/pools/tank", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    let controls = page.split("data-controls").nth(1).unwrap();
    let controls = controls.split("</ul>").next().unwrap();
    for label in ["Pause scrub", "Stop scrub", "Start TRIM"] {
        assert!(controls.contains(label), "{label}");
    }
    assert!(!page.contains("Start scrub"));
    assert!(page.contains(r#"action="/pools/tank/maintenance""#));
    assert!(page.contains(r#"<dd class="">running, "#));
    let row = page
        .split_once("data-task=\"")
        .unwrap()
        .1
        .split_once("</tr>")
        .unwrap()
        .0;
    assert!(row.contains("Pause scrub"));
    assert!(row.contains("Stop scrub"));
    assert!(!row.contains("TRIM"));
}

#[tokio::test]
async fn a_finished_scrub_says_when_how_long_and_how_many_errors() {
    for (errors, class, state, told) in [
        ("0", "", "completed", "no errors"),
        ("3", "bad", "completed with errors", "3 errors"),
    ] {
        let lab = start("scrub-running", None);
        lab.recorder.edit(Query::TaskStatus, |doc| {
            let scan = &mut doc["pools"]["tank"]["scan_stats"];
            scan["state"] = "FINISHED".into();
            scan["start_time"] = "1797460000".into();
            scan["end_time"] = "1797480000".into();
            scan["errors"] = errors.into();
        });
        let cookie = session(&lab.router).await;
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        let ago = zino_core::format::ago(now, 1_797_480_000);
        for (uri, expected) in [
            ("/", format!(r#"class="{class}">{ago}, {told}<"#)),
            (
                "/pools/tank",
                format!(r#"class="{class}">{ago}, 5 h 33 min, {told}<"#),
            ),
            ("/tasks", format!(">{state}<")),
            (
                "/tasks",
                format!(">2026-12-17 04:00:00 UTC</time>, 5 h 33 min, {told}<"),
            ),
        ] {
            let (_, page) = text(&lab.router, uri, Some(&cookie)).await;
            assert!(page.contains(&expected), "{expected}: {page}");
        }
    }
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
    let lab = start("scrub-running", Some(false));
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
    let lab = start("scrub-running", Some(false));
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
    assert_eq!(reason(&page), "plan_missing");
    assert_eq!(lab.root.commands().len(), 1);
}

#[tokio::test]
async fn concurrent_submissions_take_the_plan_once() {
    let lab = start("scrub-running", Some(false));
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
    let lab = start("scrub-running", Some(false));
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
    assert_eq!(reason(&page), "changed");
    assert!(page.contains("<li>Scrub: paused</li>"));
    assert!(page.contains("Preview again"));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn plans_expire_and_belong_to_their_session() {
    let lab = start("scrub-running", Some(false));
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
    tokio::time::advance(zino_web::web::PLAN_LIFETIME + Duration::from_secs(1)).await;
    let (status, page) = lab
        .post("/maintenance/apply", Some(&alice), &format!("plan={plan}"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&page), "expired");
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn invalid_or_disallowed_requests_get_no_plan() {
    let lab = start("scrub-running", Some(false));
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
    let missing = start("scrub-running", None);
    let cookie = session(&missing.router).await;
    let (status, page) = missing
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.pause")
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(page.contains("sudo zino helper"));
    assert!(!page.contains(r#"name="plan""#));
    let (status, _) = text(&missing.router, "/pools/tank", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK, "reading still works");

    let read_only = start("scrub-running", Some(true));
    let cookie = session(&read_only.router).await;
    let (status, page) = read_only
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.pause")
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(page.contains("--read-only"));
}

#[tokio::test]
async fn a_native_failure_shows_the_observed_state_without_success() {
    let lab = start_with(
        "scrub-running",
        Some(false),
        Run::Error(ReadError::CommandFailed),
    );
    let said = "cannot \x1b[31mscrub 'tank': <script>alert(1)</script>\nuse \u{202e}'zpool'\n";
    *lab.root.said.lock().unwrap() = NativeText::read(said.as_bytes(), true);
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
    assert_eq!(reason(&page), "command_failed");
    assert!(page.contains("Scrub: paused"));
    // Zino's own words come first, then the quotation without its control characters.
    let quoted = "cannot [31mscrub &#39;tank&#39;: &#60;script&#62;alert(1)&#60;/script&#62;\n\
                  use &#39;zpool&#39;";
    let (own, rest) = page.split_once("<pre data-native").unwrap();
    assert!(own.contains("data-reason") && own.contains("only its last 4 KiB"));
    assert!(rest.contains(quoted), "{page}");
    let (_, tasks) = text(&lab.router, "/api/v1/tasks", Some(&cookie)).await;
    let tasks: serde_json::Value = serde_json::from_str(&tasks).unwrap();
    let native = &tasks["operations"][0]["native"];
    assert_eq!(native["lines"][1], "use 'zpool'");
    assert_eq!(native["cut"], true);
    let (_, panel) = text(&lab.router, "/", Some(&cookie)).await;
    assert!(panel.contains(quoted), "{panel}");
    assert!(!page.contains("Done:"));
    assert_eq!(lab.root.commands().len(), 1);
}

#[tokio::test]
async fn a_disappearing_pool_blocks_apply() {
    let lab = start("scrub-running", Some(false));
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
    assert_eq!(reason(&page), "unknown_pool");
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_failed_root_reading_is_never_reported_as_done() {
    let lab = start("scrub-running", Some(false));
    let running = lab.root.statuses.lock().unwrap().last().unwrap().clone();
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
    assert_eq!(reason(&page), "status_failed");
    assert!(!page.contains("Done:"));
    assert!(lab.root.commands().is_empty());

    // Only the reading after the command fails: it ran, but nobody saw the result.
    *lab.root.statuses.lock().unwrap() = vec![Run::Error(ReadError::Denied), running];
    let (_, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.stop")
        .await;
    let plan = plan_id(&page);
    let (_, page) = lab
        .post("/maintenance/apply", Some(&cookie), &format!("plan={plan}"))
        .await;
    assert_eq!(reason(&page), "unverified");
    assert!(!page.contains("Done:"));
    assert_eq!(lab.root.commands().len(), 1);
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
    app.enable_writes(std::path::PathBuf::from("/nonexistent/zino.sock"));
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
    let lab = start("scrub-running", Some(false));
    let cookie = session(&lab.router).await;
    let run = |args: &'static [&'static str]| {
        let recorder = lab.recorder.clone();
        async move {
            let plan = zino::cli::Plan::parse(args).unwrap();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = zino::cli::plan(&*recorder, &plan, &mut out, &mut err)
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
    assert!(out.contains("`sudo zino helper`"));
    // Starting is not possible while a scrub runs: refused, state on stdout.
    let (status, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.start")
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let reason = "The current state does not allow this operation.";
    assert!(page.contains(reason));
    let (code, out, err) = run(&["scrub", "start", "tank"]).await;
    assert_eq!(code, zino::cli::REFUSED);
    assert!(err.contains(reason));
    assert!(out.contains("Scrub: running"));
    let (code, _, err) = run(&["scrub", "pause", "archive2"]).await;
    assert_eq!(code, zino::cli::REFUSED);
    assert!(err.contains("Pool archive2 is not imported."));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn data_errors_offer_a_scrub_of_the_damaged_files() {
    let lab = start("idle", Some(false));
    let cookie = session(&lab.router).await;
    const FOUND: &str = r#"<dd class="bad">found</dd>"#;
    let button = r#"value="scrub.errors""#;
    let (_, page) = text(&lab.router, "/pools/tank", Some(&cookie)).await;
    assert!(!page.contains(button) && !page.contains(FOUND));

    let lab = start("idle", Some(false));
    lab.recorder.edit(Query::TaskStatus, |doc| {
        doc["pools"]["tank"]["error_count"] = serde_json::json!("35")
    });
    let cookie = session(&lab.router).await;
    let (_, page) = text(&lab.router, "/pools/tank", Some(&cookie)).await;
    assert!(page.contains(button) && page.contains(FOUND), "{page}");
    // A second server reads at once; the first one keeps its sample for ten seconds.
    lab.recorder.edit(
        Query::TaskStatus,
        |doc| {
            doc["pools"]["tank"]["checkpoint_stats"] =
                serde_json::json!({"state": "EXISTS", "start_time": "1798052753", "space": "89088"})
        },
    );
    let account = Account {
        uid: 1000,
        name: "alice".into(),
    };
    let app = App::with_timeouts(lab.recorder.clone(), Pam, account, 8080, IDLE, LIFETIME);
    let other = router(app);
    let signed_in = session(&other).await;
    let (_, dashboard) = text(&other, "/", Some(&signed_in)).await;
    assert!(dashboard.contains("tank has data errors"), "{dashboard}");
    assert!(dashboard.contains("tank has a checkpoint"));
    let (_, pool) = text(&other, "/pools/tank", Some(&signed_in)).await;
    let pool = pool.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(pool.contains("Holds 87.0 KiB and blocks changes"), "{pool}");
    lab.recorder.edit(Query::TaskStatus, |doc| {
        doc["pools"]["tank"]["checkpoint_stats"] = serde_json::Value::Null
    });

    let (_, page) = lab
        .post("/pools/tank/maintenance", Some(&cookie), "op=scrub.errors")
        .await;
    assert!(page.contains("/usr/sbin/zpool scrub -e -- tank"));
    assert!(page.contains("not in the task panel"));
    // The helper still reads a clean pool, so the plan no longer holds.
    let plan = plan_id(&page);
    let (_, page) = lab
        .post("/maintenance/apply", Some(&cookie), &format!("plan={plan}"))
        .await;
    assert!(
        !page.contains("Done:") && lab.root.commands().is_empty(),
        "{page}"
    );
}
