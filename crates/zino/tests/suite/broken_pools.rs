//! One unusual pool must not hide the others.
//!
//! No guest capture contains these states. The edits follow what `zpool status -j`
//! prints in OpenZFS 2.3.9 and 2.4.4 (`cmd/zpool/zpool_main.c`).

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::common::helper::{Fake, granted};
use crate::common::lab::Lab;
use crate::common::router::{plan_id, reason, session, text};
use crate::common::{Recorder, change, guest, ok, tank_stage};
use zino::cli::{self, FAILED};
use zino_core::maintenance::{OPS, Op, observe};
use zino_core::query::{Query, Run};
use zino_core::reason::Reason;
use zino_core::zpool::ReadError;
use zino_helper::{self as helper, Request};

/// `tank` is scrubbing; `edit` changes how both status readings describe `archive`.
fn host(edit: impl Fn(&mut Value)) -> Recorder {
    let mut runner = guest();
    change(&mut runner, Query::PoolStatus, |doc| {
        edit(&mut doc["pools"]["archive"])
    });
    let Run::Success { stdout, .. } = &runner.replies[&Query::PoolStatus] else {
        unreachable!()
    };
    let archive = serde_json::from_slice::<Value>(stdout).unwrap()["pools"]["archive"].clone();
    runner
        .replies
        .insert(Query::TaskStatus, tank_stage("scrub-running"));
    change(&mut runner, Query::TaskStatus, |doc| {
        doc["pools"]["archive"] = archive
    });
    runner
}

fn lab(edit: impl Fn(&mut Value)) -> Lab {
    let recorder = host(edit);
    let root = Fake::with(vec![recorder.replies[&Query::TaskStatus].clone()]);
    Lab::start(recorder, root, Some)
}

async fn json(lab: &Lab, cookie: &str, path: &str) -> Value {
    let (status, body) = text(&lab.router, path, Some(cookie)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    serde_json::from_str(&body).unwrap()
}

/// `tank` keeps its topology, its running scrub and its maintenance plans.
async fn assert_tank_is_unaffected(lab: &Lab, cookie: &str) {
    let inventory = json(lab, cookie, "/api/v1/inventory").await;
    let tank = &inventory["topology"]["data"]["tank"];
    assert_eq!(tank["state"], "ONLINE", "{}", inventory["topology"]);
    let tasks = json(lab, cookie, "/api/v1/tasks").await;
    assert!(tasks["error"].is_null(), "{tasks}");
    let scrub = tasks["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["pool"] == "tank" && t["kind"] == "scrub")
        .unwrap();
    assert_eq!(
        (&scrub["state"], &scrub["stale"]),
        (&json!("running"), &json!(false))
    );
    let (status, page) = lab
        .post("/pools/tank/maintenance", Some(cookie), "op=scrub.pause")
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    plan_id(&page);
}

/// `zpool replace -s` on a pool that was never scrubbed: only `rebuild_stats`.
fn rebuild(state: &'static str) -> impl Fn(&mut Value) {
    move |pool| {
        pool["scan_stats"] = json!({"rebuild_stats": {"mirror-0": {
            "name": "mirror-0", "vdev_type": "mirror", "guid": "1", "class": "normal",
            "state": state, "start_time": "1766000000", "end_time": "0",
            "scan_time": "1000000", "scanned": "4096", "issued": "4096", "rebuilt": "4096",
            "to_scan": "246784", "errors": "0", "pass_time": "1000000",
            "pass_scanned": "4096", "pass_issued": "4096", "pass_skipped": "0"
        }}});
    }
}

#[tokio::test]
async fn a_sequential_rebuild_is_work_without_progress_and_blocks_a_scrub() {
    for (native, shown) in [("ACTIVE", "running"), ("SOMETHING_NEW", "unknown")] {
        let lab = lab(rebuild(native));
        let cookie = session(&lab.router).await;
        assert_tank_is_unaffected(&lab, &cookie).await;
        let tasks = json(&lab, &cookie, "/api/v1/tasks").await;
        assert_eq!(tasks["pool_errors"], json!({}));
        let task = tasks["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["pool"] == "archive")
            .unwrap();
        assert_eq!(
            (&task["kind"], &task["state"]),
            (&json!("resilver"), &json!(shown))
        );
        assert_eq!(task["total_bytes"], 0, "progress is unknown");
        assert!(task["started_at"].is_null() && task["errors"].is_null());
        // Native ZFS answers EBUSY here.
        let (status, page) = lab
            .post(
                "/pools/archive/maintenance",
                Some(&cookie),
                "op=scrub.start",
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{page}");
        assert!(page.contains(&format!("<li>Resilver: {shown}</li>")));
    }
}

#[tokio::test]
async fn an_active_rebuild_outranks_an_earlier_scan() {
    for state in ["scrub-paused", "timer-scrub-finished", "resilver-finished"] {
        let Run::Success { stdout, .. } = tank_stage(state) else {
            unreachable!()
        };
        let mut doc: Value = serde_json::from_slice(&stdout).unwrap();
        let mut rebuilding = json!({});
        rebuild("ACTIVE")(&mut rebuilding);
        doc["pools"]["tank"]["scan_stats"]["rebuild_stats"] =
            rebuilding["scan_stats"]["rebuild_stats"].clone();
        let reading = ok(&serde_json::to_vec(&doc).unwrap());
        let observed = observe(reading.capture(), "tank").unwrap().unwrap();
        for op in OPS {
            if op.name().starts_with("scrub") {
                assert!(!op.allowed(&observed), "{state}: {}", op.name());
            }
        }
    }
}

#[tokio::test]
async fn a_finished_rebuild_leaves_the_pool_idle() {
    for native in ["COMPLETE", "CANCELED"] {
        let lab = lab(rebuild(native));
        let cookie = session(&lab.router).await;
        assert_tank_is_unaffected(&lab, &cookie).await;
        let tasks = json(&lab, &cookie, "/api/v1/tasks").await;
        assert_eq!(tasks["tasks"].as_array().unwrap().len(), 1, "{tasks}");
        let (status, page) = lab
            .post(
                "/pools/archive/maintenance",
                Some(&cookie),
                "op=scrub.start",
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{page}");
    }
}

#[tokio::test]
async fn a_suspended_pool_keeps_its_topology_and_never_reads_online() {
    let mut recorder = host(|pool| {
        pool["state"] = json!("SUSPENDED");
        pool["vdevs"]["archive"]["state"] = json!("ONLINE");
    });
    change(&mut recorder, Query::PoolList, |doc| {
        doc["pools"]["archive"]["properties"]["health"]["value"] = json!("SUSPENDED")
    });
    let root = Fake::with(vec![recorder.replies[&Query::TaskStatus].clone()]);
    let lab = Lab::start(recorder, root, Some);
    let cookie = session(&lab.router).await;
    assert_tank_is_unaffected(&lab, &cookie).await;
    let topology = json(&lab, &cookie, "/api/v1/inventory").await["topology"].clone();
    assert_eq!(topology["errors"], json!({}));
    let archive = &topology["data"]["archive"];
    assert_eq!(archive["state"], "SUSPENDED");
    assert_eq!(
        archive["vdevs"]["mirror-0"]["vdevs"]["vdd"]["state"],
        "FAULTED"
    );
    let (_, page) = text(&lab.router, "/pools/archive", Some(&cookie)).await;
    assert!(page.contains("SUSPENDED") && page.contains(r#"data-vdev="vdd""#));
}

#[tokio::test]
async fn a_device_named_like_its_pool_is_accepted() {
    // `zpool` looks the device up by name and prints the root's type, GUID and state.
    let named_like_pool = |pool: &mut Value| {
        let root = &mut pool["vdevs"]["archive"];
        let mut device = root.clone();
        device.as_object_mut().unwrap().remove("vdevs");
        device["trim_state"] = json!("ACTIVE");
        device["trim_notsup"] = json!("0");
        device["trimmed"] = json!("1");
        device["to_trim"] = json!("2");
        root["vdevs"] = json!({"archive": device});
    };
    let lab = lab(named_like_pool);
    let cookie = session(&lab.router).await;
    assert_tank_is_unaffected(&lab, &cookie).await;
    let topology = json(&lab, &cookie, "/api/v1/inventory").await["topology"].clone();
    assert_eq!(topology["errors"], json!({}));
    assert!(topology["data"]["archive"]["vdevs"]["archive"].is_object());
    let tasks = json(&lab, &cookie, "/api/v1/tasks").await;
    assert_eq!(tasks["pool_errors"], json!({}));
    let trim = tasks["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["pool"] == "archive")
        .unwrap();
    assert_eq!(
        (&trim["done_bytes"], &trim["total_bytes"]),
        (&json!(1), &json!(2))
    );
}

#[tokio::test]
async fn an_unreadable_pool_shows_its_own_error_and_refuses_plans() {
    type Edit = fn(&mut Value);
    let cases: [(Edit, &str); 4] = [
        (
            |pool| pool["pool_guid"] = json!("not a GUID"),
            "invalid_output",
        ),
        (
            |pool| pool["pool_guid"] = json!("42"),
            "inconsistent_identity",
        ),
        (|pool| pool["vdevs"] = json!([]), "invalid_output"),
        (|pool| *pool = json!("gone"), "invalid_output"),
    ];
    for (edit, code) in cases {
        let lab = lab(edit);
        let cookie = session(&lab.router).await;
        assert_tank_is_unaffected(&lab, &cookie).await;

        let topology = json(&lab, &cookie, "/api/v1/inventory").await["topology"].clone();
        assert_eq!(topology["errors"], json!({"archive": code}));
        assert!(topology["data"].get("archive").is_none());
        let tasks = json(&lab, &cookie, "/api/v1/tasks").await;
        assert_eq!(tasks["pool_errors"], json!({"archive": code}));

        let (_, dashboard) = text(&lab.router, "/", Some(&cookie)).await;
        assert!(dashboard.contains("DEGRADED (status unreadable)"));
        assert!(!dashboard.contains("ONLINE (status unreadable)"));
        // Its redundancy and its last scrub.
        assert_eq!(dashboard.matches(">unknown</td>").count(), 2);
        let (_, list) = text(&lab.router, "/tasks", Some(&cookie)).await;
        for page in [&dashboard, &list] {
            assert!(page.contains("Could not read task status of archive"));
            assert!(!page.contains("No scrub, resilver or TRIM observed"));
        }
        let (_, page) = text(&lab.router, "/pools/archive", Some(&cookie)).await;
        assert!(page.contains("Could not read the topology of this pool"));
        assert!(!page.contains("data-controls"));

        let (status, page) = lab
            .post(
                "/pools/archive/maintenance",
                Some(&cookie),
                "op=scrub.start",
            )
            .await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{page}");
        assert_eq!(reason(&page), "read_failed");
        assert!(lab.root.commands().is_empty());
        // The helper refuses on its own reading, even for a plan made earlier.
        let healthy = host(|_| {}).replies[&Query::TaskStatus].clone();
        let expect = observe(healthy.capture(), "archive").unwrap().unwrap();
        let request = Request::apply(Op::ScrubStart, "archive", expect);
        let body = serde_json::to_vec(&request).unwrap();
        let reply = helper::handle(&*lab.root, false, &granted(None), &body).await;
        assert_eq!(reply.reason, Some(Reason::StatusFailed));
        assert!(lab.root.commands().is_empty());
    }
}

#[tokio::test]
async fn a_pool_that_becomes_unreadable_keeps_its_tasks_as_stale() {
    let lab = lab(|_| {});
    lab.recorder.edit(Query::TaskStatus, |doc| {
        let scan = doc["pools"]["tank"]["scan_stats"].clone();
        doc["pools"]["archive"]["scan_stats"] = scan;
    });
    let cookie = session(&lab.router).await;
    let before = json(&lab, &cookie, "/api/v1/tasks").await;
    assert_eq!(before["tasks"].as_array().unwrap().len(), 2);
    lab.recorder.edit(Query::TaskStatus, |doc| {
        doc["pools"]["archive"]["pool_guid"] = json!("42")
    });
    // Readings are shared for this long.
    tokio::time::sleep(zino_web::live::BUSY).await;
    let after = json(&lab, &cookie, "/api/v1/tasks").await;
    for task in after["tasks"].as_array().unwrap() {
        assert_eq!(task["state"], "running");
        assert_eq!(task["stale"], task["pool"] == "archive", "{task}");
    }
    assert_eq!(
        after["pool_errors"],
        json!({"archive": "inconsistent_identity"})
    );
}

#[tokio::test]
async fn pools_that_share_a_guid_are_both_unreadable() {
    let recorder = host(|_| {});
    let tank = tank_stage("scrub-running");
    let Run::Success { stdout, .. } = tank else {
        unreachable!()
    };
    let doc: Value = serde_json::from_slice(&stdout).unwrap();
    let leaf = &doc["pools"]["tank"]["vdevs"]["tank"]["vdevs"]["mirror-0"]["vdevs"]["vdb"];
    let guid = leaf["guid"].clone();
    recorder.edit(Query::TaskStatus, |doc| {
        doc["pools"]["archive"]["vdevs"]["archive"]["vdevs"]["mirror-0"]["guid"] = guid
    });
    let reading = zino_core::query::Runner::run(&recorder, Query::TaskStatus).await;
    for pool in ["tank", "archive"] {
        assert_eq!(
            observe(reading.capture(), pool),
            Err(ReadError::InconsistentIdentity),
            "{pool}"
        );
    }
}

#[tokio::test]
async fn truncated_status_stays_an_error_for_every_pool() {
    let mut recorder = host(|_| {});
    for query in [Query::PoolStatus, Query::TaskStatus] {
        let Some(Run::Success { stdout, .. }) = recorder.replies.get_mut(&query) else {
            unreachable!()
        };
        stdout.truncate(stdout.len() - 2);
    }
    let lab = Lab::start(recorder, Fake::new(&["idle"]), Some);
    let cookie = session(&lab.router).await;
    let inventory = json(&lab, &cookie, "/api/v1/inventory").await;
    assert_eq!(inventory["topology"], json!({"error": "invalid_output"}));
    let tasks = json(&lab, &cookie, "/api/v1/tasks").await;
    assert_eq!(tasks["error"], "invalid_output");
}

#[tokio::test]
async fn the_terminal_lists_readable_tasks_and_fails_for_the_unreadable_pool() {
    let runner = host(|pool| pool["pool_guid"] = json!("42"));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cli::tasks(&runner, &mut out, &mut err).await.unwrap();
    let (out, err) = (
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    );
    assert_eq!(code, FAILED);
    assert!(out.contains("pool       tank"), "{out}");
    assert!(
        err.contains("cannot read task status of archive: inconsistent identity."),
        "{err}"
    );
}

#[tokio::test(start_paused = true)]
async fn follow_names_the_pool_that_becomes_unreadable() {
    let runner = Arc::new(host(|_| {}));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let stop = async {
        tokio::time::sleep(Duration::from_secs(3)).await;
        runner.edit(Query::TaskStatus, |doc| {
            doc["pools"]["archive"]["pool_guid"] = json!("42")
        });
        tokio::time::sleep(Duration::from_secs(2)).await;
    };
    cli::follow(&runner, &mut out, &mut err, stop)
        .await
        .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.contains("task status of archive failed: inconsistent identity."),
        "{out}"
    );
    assert!(!out.contains("(stale)"), "{out}");
}
