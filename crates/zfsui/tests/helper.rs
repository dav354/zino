//! The write helper's validation and socket, without root or ZFS.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

use common::helper::{Fake, Scratch, listing, media, own_uid, set_source, whole_tank};
use common::stage;
use serde_json::json;
use zfsui::change::{PropertyChange, Setting, Snapshot, Target};
use zfsui::dataset::Source;
use zfsui::helper::{
    self, DatasetRequest, Grant, GrantError, Listen, Reason, Request, Response, StartError,
    Unreachable,
};
use zfsui::host::{Query, Run};
use zfsui::maintenance::{Observed, Op, observe};
use zfsui::zpool::ReadError;

fn observed(name: &str) -> Observed {
    observe(stage(name).capture(), "tank").unwrap().unwrap()
}

fn line(request: &Request) -> Vec<u8> {
    serde_json::to_vec(request).unwrap()
}

async fn ask(root: &Fake, read_only: bool, body: &[u8]) -> Response {
    helper::handle(root, read_only, None, body).await
}

async fn scope(root: &Fake, grant: Option<&Grant>) -> Response {
    let body = serde_json::to_vec(&DatasetRequest::scope()).unwrap();
    helper::handle(root, false, grant, &body).await
}

#[tokio::test]
async fn the_grant_binds_the_native_name_pool_and_dataset() {
    let root = Fake::inventory(&["idle"]);
    assert_eq!(helper::resolve(&root, "tank/media").await, Ok(media()));
    for name in [
        "tank/media/",
        "/tank",
        "-h",
        "tank@snap",
        "tank//media",
        "tank/..",
        "",
    ] {
        assert_eq!(
            helper::resolve(&root, name).await,
            Err(GrantError::InvalidName),
            "{name:?}"
        );
    }
    for name in ["tank/media-old", "tank/media/missing", "other"] {
        assert_eq!(
            helper::resolve(&root, name).await,
            Err(GrantError::Missing),
            "{name}"
        );
    }
    root.set(Query::DatasetList, Run::Error(ReadError::Denied));
    assert_eq!(
        helper::resolve(&root, "tank/media").await,
        Err(GrantError::Unreadable)
    );
    let root = Fake::inventory(&["idle"]);
    root.set(Query::PoolList, Run::Error(ReadError::TimedOut));
    assert_eq!(
        helper::resolve(&root, "tank/media").await,
        Err(GrantError::Unreadable)
    );
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn scope_reports_the_grant_only_while_it_still_names_the_same_dataset() {
    let root = Fake::inventory(&["idle"]);
    // The existing helper command grants no dataset writes.
    for read_only in [false, true] {
        let body = serde_json::to_vec(&DatasetRequest::scope()).unwrap();
        let plain = helper::handle(&root, read_only, None, &body).await;
        assert!(plain.ok && plain.scope.is_none() && plain.reason.is_none());
        assert_eq!(plain.read_only, read_only);
    }
    let granted = scope(&root, Some(&media())).await;
    assert!(granted.ok, "{granted:?}");
    assert_eq!(granted.scope, Some(media()));

    // Replaced under the same name.
    root.edit(Query::DatasetList, |doc| {
        doc["datasets"]["tank/media"]["properties"]["guid"]["value"] = json!("42");
    });
    let replaced = scope(&root, Some(&media())).await;
    assert!(!replaced.ok);
    assert_eq!(replaced.reason, Some(Reason::ScopeChanged));
    assert_eq!(replaced.scope, Some(media()));

    // Renamed away, then the pool re-created with another GUID.
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::DatasetList, |doc| {
        let datasets = doc["datasets"].as_object_mut().unwrap();
        let mut moved = datasets.remove("tank/media").unwrap();
        moved["name"] = json!("tank/media-old");
        datasets.insert("tank/media-old".into(), moved);
    });
    assert_eq!(
        scope(&root, Some(&media())).await.reason,
        Some(Reason::ScopeChanged)
    );
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::PoolList, |doc| {
        doc["pools"]["tank"]["pool_guid"] = json!("7");
        doc["pools"]["tank"]["properties"]["guid"]["value"] = json!("7");
    });
    assert_eq!(
        scope(&root, Some(&media())).await.reason,
        Some(Reason::ScopeChanged)
    );
    root.set(Query::DatasetList, Run::Error(ReadError::Denied));
    let unreadable = scope(&root, Some(&media())).await;
    assert!(!unreadable.ok);
    assert_eq!(unreadable.reason, Some(Reason::StatusFailed));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn dataset_requests_never_fall_back_to_another_version_or_shape() {
    let root = Fake::inventory(&["scrub-running"]);
    let grant = Some(media());
    for (body, reason) in [
        // A maintenance operation sent as version 2.
        (
            json!({"version": 2, "op": "scrub.pause", "pool": "tank"}),
            Reason::BadRequest,
        ),
        (json!({"version": 2, "op": "destroy"}), Reason::BadRequest),
        (
            json!({"version": 2, "op": "scope", "dataset": "tank"}),
            Reason::BadRequest,
        ),
        (json!({"version": 2}), Reason::BadRequest),
        (json!({"version": "2", "op": "scope"}), Reason::BadRequest),
        (json!([2, "scope"]), Reason::BadRequest),
        // A dataset operation sent as version 1.
        (
            json!({"version": 1, "op": "scope"}),
            Reason::UnknownOperation,
        ),
        (
            json!({"version": 3, "op": "scope"}),
            Reason::UnsupportedVersion,
        ),
    ] {
        let line = serde_json::to_vec(&body).unwrap();
        let response = helper::handle(&root, false, grant.as_ref(), &line).await;
        assert!(!response.ok, "{body}");
        assert_eq!(response.reason, Some(reason), "{body}");
        assert!(response.scope.is_none(), "{body}");
    }
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn hello_reports_the_mode_and_runs_nothing() {
    let root = Fake::new(&["idle"]);
    for read_only in [false, true] {
        let response = ask(&root, read_only, &line(&Request::hello())).await;
        assert!(response.ok);
        assert_eq!(response.read_only, read_only);
    }
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn malformed_and_unknown_requests_run_nothing() {
    let root = Fake::new(&["scrub-running"]);
    let running = observed("scrub-running");
    let mut hello_with_pool = Request::hello();
    hello_with_pool.pool = Some("tank".into());
    let mut future = Request::apply(Op::ScrubPause, "tank", running.clone());
    future.version = 3;
    let mut unknown = Request::apply(Op::ScrubPause, "tank", running.clone());
    unknown.op = "zfs.destroy".into();
    let mut option = Request::apply(Op::ScrubPause, "-h", running.clone());
    option.pool = Some("-h".into());
    let mut no_expect = Request::apply(Op::ScrubPause, "tank", running.clone());
    no_expect.expect = None;
    let cases: Vec<(Vec<u8>, Reason)> = vec![
        (b"not json".to_vec(), Reason::BadRequest),
        (
            br#"{"version":1,"op":"hello","argv":["rm"]}"#.to_vec(),
            Reason::BadRequest,
        ),
        (line(&hello_with_pool), Reason::BadRequest),
        (line(&future), Reason::UnsupportedVersion),
        (line(&unknown), Reason::UnknownOperation),
        (line(&option), Reason::InvalidPool),
        (line(&no_expect), Reason::BadRequest),
    ];
    for (body, reason) in cases {
        let response = ask(&root, false, &body).await;
        assert!(!response.ok);
        assert_eq!(
            response.reason,
            Some(reason),
            "{}",
            String::from_utf8_lossy(&body)
        );
    }
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_valid_pause_runs_one_fixed_command_and_reports_the_new_state() {
    let root = Fake::new(&["scrub-running", "scrub-paused"]);
    let request = Request::apply(Op::ScrubPause, "tank", observed("scrub-running"));
    let response = ask(&root, false, &line(&request)).await;
    assert!(response.ok, "{response:?}");
    assert_eq!(root.commands(), [["scrub", "-p", "--", "tank"]]);
    assert_eq!(response.observed, Some(observed("scrub-paused")));
}

#[tokio::test]
async fn stale_wrong_and_disallowed_requests_are_refused_with_the_current_state() {
    // The scrub was paused over SSH after the plan was made.
    let root = Fake::new(&["scrub-paused"]);
    let stale = Request::apply(Op::ScrubPause, "tank", observed("scrub-running"));
    let response = ask(&root, false, &line(&stale)).await;
    assert_eq!(response.reason, Some(Reason::Stale));
    assert_eq!(response.observed, Some(observed("scrub-paused")));

    let current = observed("scrub-paused");
    let not_allowed = Request::apply(Op::ScrubPause, "tank", current.clone());
    assert_eq!(
        ask(&root, false, &line(&not_allowed)).await.reason,
        Some(Reason::NotAllowed)
    );

    let mut other_guid = current.clone();
    other_guid.guid = "42".into();
    let replaced = Request::apply(Op::ScrubStop, "tank", other_guid);
    assert_eq!(
        ask(&root, false, &line(&replaced)).await.reason,
        Some(Reason::IdentityChanged)
    );

    let missing = Request::apply(Op::ScrubStop, "archive", current.clone());
    assert_eq!(
        ask(&root, false, &line(&missing)).await.reason,
        Some(Reason::UnknownPool)
    );

    let read_only = Request::apply(Op::ScrubStop, "tank", current);
    assert_eq!(
        ask(&root, true, &line(&read_only)).await.reason,
        Some(Reason::ReadOnly)
    );
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn unreadable_status_and_failed_commands_never_report_success() {
    let mut root = Fake::new(&["scrub-running"]);
    root.statuses = Mutex::new(vec![Run::Error(ReadError::Denied)]);
    let request = Request::apply(Op::ScrubStop, "tank", observed("scrub-running"));
    assert_eq!(
        ask(&root, false, &line(&request)).await.reason,
        Some(Reason::StatusFailed)
    );
    assert!(root.commands().is_empty());

    let mut failing = Fake::new(&["scrub-running"]);
    failing.command = Run::Error(ReadError::CommandFailed);
    let response = ask(&failing, false, &line(&request)).await;
    assert!(!response.ok);
    assert_eq!(response.reason, Some(Reason::CommandFailed));
    assert_eq!(response.observed, Some(observed("scrub-running")));
    assert_eq!(failing.commands().len(), 1);
}

#[tokio::test]
async fn every_operation_uses_its_fixed_arguments() {
    for (op, stage_name, args) in [
        (Op::ScrubStart, "idle", vec!["scrub", "--", "tank"]),
        (
            Op::ScrubStop,
            "scrub-paused",
            vec!["scrub", "-s", "--", "tank"],
        ),
        (Op::TrimStart, "idle", vec!["trim", "--", "tank"]),
        (
            Op::TrimSuspend,
            "trim-running",
            vec!["trim", "-s", "--", "tank"],
        ),
        (
            Op::TrimCancel,
            "trim-suspended",
            vec!["trim", "-c", "--", "tank"],
        ),
    ] {
        let root = Fake::new(&[stage_name]);
        let response = ask(
            &root,
            false,
            &line(&Request::apply(op, "tank", observed(stage_name))),
        )
        .await;
        assert!(response.ok, "{op:?}: {response:?}");
        assert_eq!(root.commands(), [args], "{op:?}");
    }
}

#[tokio::test]
async fn the_socket_serves_its_operator_and_disappears_on_stop() {
    let scratch = Scratch::new();
    let listen = scratch.listen(own_uid());
    let listener = helper::bind(&listen).unwrap();
    let meta = std::fs::metadata(&listen.socket).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let dir = std::fs::metadata(listen.socket.parent().unwrap()).unwrap();
    assert_eq!(dir.permissions().mode() & 0o777, 0o755);
    // A second helper refuses while this one answers.
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let socket = listen.socket.clone();
    let log = std::sync::Arc::new(Mutex::new(Vec::new()));
    let entries = log.clone();
    let server = tokio::spawn(async move {
        let root = Fake::new(&["scrub-running", "scrub-paused"]);
        helper::serve(
            &root,
            &listen,
            listener,
            async {
                let _ = stopped.await;
            },
            |l| entries.lock().unwrap().push(l),
        )
        .await;
    });
    let hello = helper::call(&socket, &Request::hello()).await.unwrap();
    assert!(hello.ok && !hello.read_only);
    let second = scratch.listen(own_uid());
    assert!(matches!(
        helper::bind(&second),
        Err(StartError::AlreadyRunning)
    ));
    let mut pause = Request::apply(Op::ScrubPause, "tank", observed("scrub-running"));
    assert!(helper::call(&socket, &pause).await.unwrap().ok);
    pause.pool = Some("tank\nforged".into());
    pause.op = "forged\u{1b}[2J".into();
    assert!(!helper::call(&socket, &pause).await.unwrap().ok);
    stop.send(()).unwrap();
    server.await.unwrap();
    assert!(!socket.exists(), "the socket is removed on stop");
    assert_eq!(
        helper::call(&socket, &Request::hello()).await,
        Err(Unreachable::NotRunning)
    );
    let log = log.lock().unwrap();
    assert!(
        log.iter()
            .all(|l| !l.contains("forged") && !l.contains(char::is_control))
    );
    assert!(
        log.iter()
            .any(|l| l.ends_with("op=scrub.pause pool=tank result=done")),
        "{log:?}"
    );
}

#[tokio::test]
async fn the_socket_answers_scope_and_logs_only_the_operation() {
    let scratch = Scratch::new();
    let listen = Listen {
        datasets: Some(media()),
        ..scratch.listen(own_uid())
    };
    let (mut ours, theirs) = tokio::net::UnixStream::pair().unwrap();
    let mut body = serde_json::to_vec(&DatasetRequest::scope()).unwrap();
    body.push(b'\n');
    tokio::io::AsyncWriteExt::write_all(&mut ours, &body)
        .await
        .unwrap();
    let root = Fake::inventory(&["idle"]);
    let entry = helper::answer(&root, &listen, theirs).await.unwrap();
    assert!(entry.ends_with("op=dataset.scope result=done"), "{entry}");
    let mut reply = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut ours, &mut reply)
        .await
        .unwrap();
    let response: Response = serde_json::from_str(&reply).unwrap();
    assert_eq!(response.scope, Some(media()));
}

#[tokio::test]
async fn other_peers_are_refused_before_reading_their_request() {
    let scratch = Scratch::new();
    let me = own_uid();
    // Pretend the helper serves someone else; this test's process is then a stranger.
    let listen = Listen {
        operator: me + 1,
        ..scratch.listen(me)
    };
    let (ours, theirs) = tokio::net::UnixStream::pair().unwrap();
    let root = Fake::new(&["scrub-running"]);
    let entry = helper::answer(&root, &listen, theirs).await.unwrap();
    assert_eq!(entry, format!("refused peer uid={me}"));
    let mut ours = ours;
    let mut body = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut ours, &mut body)
        .await
        .unwrap();
    let response: Response = serde_json::from_str(&body).unwrap();
    assert_eq!(response.reason, Some(Reason::WrongPeer));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn unsafe_directories_and_stale_sockets() {
    let scratch = Scratch::new();
    let listen = scratch.listen(own_uid());
    let dir = listen.socket.parent().unwrap().to_owned();
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(matches!(
        helper::bind(&listen),
        Err(StartError::UnsafeDirectory)
    ));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let wrong_owner = Listen {
        directory_owner: listen.directory_owner + 1,
        ..scratch.listen(own_uid())
    };
    assert!(matches!(
        helper::bind(&wrong_owner),
        Err(StartError::UnsafeDirectory)
    ));
    // A socket left behind by a killed helper is replaced.
    drop(std::os::unix::net::UnixListener::bind(&listen.socket).unwrap());
    assert!(listen.socket.exists());
    assert!(helper::bind(&listen).is_ok());
    // A symlink in place of the directory is refused.
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let via_link = Listen {
        socket: link.join("x.sock"),
        ..scratch.listen(own_uid())
    };
    assert!(matches!(
        helper::bind(&via_link),
        Err(StartError::UnsafeDirectory)
    ));
}

const CREATED: u64 = 1_797_788_706;

fn target(name: &str, guid: &str) -> Target {
    Target {
        name: name.into(),
        guid: guid.into(),
    }
}

fn media_tree(name: &str) -> Snapshot {
    Snapshot {
        dataset: "tank/media".into(),
        recursive: true,
        name: name.into(),
        targets: vec![
            target("tank/media", "11342623268545973122"),
            target("tank/media/photos", "8299729217290187709"),
        ],
    }
}

async fn take(root: &Fake, grant: Option<&Grant>, plan: Snapshot) -> Response {
    let body = serde_json::to_vec(&DatasetRequest::snapshot(media(), plan)).unwrap();
    helper::handle(root, false, grant, &body).await
}

#[tokio::test]
async fn a_recursive_snapshot_runs_one_explicit_command_and_reads_back_every_name() {
    let root = Fake::inventory(&["idle"]);
    let tree = Query::SnapshotTree("tank/media".into());
    root.set(tree.clone(), listing(&["tank/media/photos@taken"]));
    root.after_zfs.lock().unwrap().insert(
        tree,
        listing(&[
            "tank/media@daily",
            "tank/media/photos@daily",
            "tank/media/photos@taken",
        ]),
    );
    let response = take(&root, Some(&media()), media_tree("daily")).await;
    assert!(response.ok, "{response:?}");
    assert_eq!(
        root.commands(),
        [[
            "snapshot",
            "--",
            "tank/media@daily",
            "tank/media/photos@daily"
        ]]
    );
    let created = response.created.unwrap();
    assert_eq!(
        created.keys().collect::<Vec<_>>(),
        ["tank/media/photos@daily", "tank/media@daily"]
    );
    assert!(created.values().all(|&at| at == CREATED));
}

#[tokio::test]
async fn a_single_snapshot_names_only_the_selected_dataset() {
    let root = Fake::inventory(&["idle"]);
    let own = Query::Snapshots("tank/media/photos".into());
    root.set(own.clone(), listing(&[]));
    root.after_zfs
        .lock()
        .unwrap()
        .insert(own, listing(&["tank/media/photos@daily"]));
    let plan = Snapshot {
        dataset: "tank/media/photos".into(),
        recursive: false,
        name: "daily".into(),
        targets: vec![target("tank/media/photos", "8299729217290187709")],
    };
    let response = take(&root, Some(&media()), plan).await;
    assert!(response.ok, "{response:?}");
    assert_eq!(
        root.commands(),
        [["snapshot", "--", "tank/media/photos@daily"]]
    );
}

#[tokio::test]
async fn snapshot_plans_outside_the_grant_or_malformed_run_nothing() {
    let root = Fake::inventory(&["idle"]);
    root.set(Query::SnapshotTree("tank/media".into()), listing(&[]));
    let mut other = media();
    other.guid = "42".into();
    let outside = |dataset: &str, name: &str, guid: &str| Snapshot {
        dataset: dataset.into(),
        recursive: false,
        name: "daily".into(),
        targets: vec![target(name, guid)],
    };
    let mut forged = media_tree("daily");
    forged
        .targets
        .push(target("tank/volume", "5538239948901493422"));
    let mut single_with_children = media_tree("daily");
    single_with_children.recursive = false;
    let mut unsorted = media_tree("daily");
    unsorted.targets.reverse();
    let mut duplicate = media_tree("daily");
    duplicate.targets[1] = duplicate.targets[0].clone();
    let mut empty = media_tree("daily");
    empty.targets.clear();
    let cases = [
        (None, media_tree("daily"), Reason::NotGranted),
        (Some(&other), media_tree("daily"), Reason::NotGranted),
        (
            Some(&media()),
            outside("tank", "tank", "802567820450114399"),
            Reason::NotGranted,
        ),
        (
            Some(&media()),
            outside("tank/media-old", "tank/media-old", "1"),
            Reason::NotGranted,
        ),
        (
            Some(&media()),
            outside("archive", "archive", "11262901181072576732"),
            Reason::NotGranted,
        ),
        (Some(&media()), forged, Reason::BadRequest),
        (Some(&media()), single_with_children, Reason::BadRequest),
        (Some(&media()), unsorted, Reason::BadRequest),
        (Some(&media()), duplicate, Reason::BadRequest),
        (Some(&media()), empty, Reason::BadRequest),
        (Some(&media()), media_tree(""), Reason::BadRequest),
        (Some(&media()), media_tree("-r"), Reason::BadRequest),
        (Some(&media()), media_tree("a/b"), Reason::BadRequest),
        (Some(&media()), media_tree("a@b"), Reason::BadRequest),
        (
            Some(&media()),
            media_tree(&"x".repeat(240)),
            Reason::BadRequest,
        ),
    ];
    for (grant, plan, reason) in cases {
        let label = format!("{grant:?} {plan:?}");
        let response = take(&root, grant, plan).await;
        assert!(!response.ok, "{label}");
        assert_eq!(response.reason, Some(reason), "{label}");
    }
    // A read-only helper never has a grant, but refuses on its own too.
    let body = serde_json::to_vec(&DatasetRequest::snapshot(media(), media_tree("d"))).unwrap();
    let read_only = helper::handle(&root, true, Some(&media()), &body).await;
    assert_eq!(read_only.reason, Some(Reason::ReadOnly));
    // Unknown fields inside the plan are not ignored.
    let mut doc: serde_json::Value = serde_json::from_slice(&body).unwrap();
    doc["op"]["snapshot"]["plan"]["flags"] = json!(["-r"]);
    let extra = helper::handle(
        &root,
        false,
        Some(&media()),
        &serde_json::to_vec(&doc).unwrap(),
    )
    .await;
    assert_eq!(extra.reason, Some(Reason::BadRequest));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_changed_subtree_or_new_collision_stops_the_plan() {
    let tree = Query::SnapshotTree("tank/media".into());
    let fresh = || {
        let root = Fake::inventory(&["idle"]);
        root.set(tree.clone(), listing(&[]));
        root
    };
    // A child was added after review.
    let root = fresh();
    root.edit(Query::DatasetList, |doc| {
        let mut child = doc["datasets"]["tank/media/photos"].clone();
        child["name"] = json!("tank/media/new");
        child["properties"]["guid"]["value"] = json!("77");
        doc["datasets"]["tank/media/new"] = child;
    });
    assert_eq!(
        take(&root, Some(&media()), media_tree("daily"))
            .await
            .reason,
        Some(Reason::Stale)
    );
    // A child was replaced under the same name.
    let root = fresh();
    root.edit(Query::DatasetList, |doc| {
        doc["datasets"]["tank/media/photos"]["properties"]["guid"]["value"] = json!("77");
    });
    assert_eq!(
        take(&root, Some(&media()), media_tree("daily"))
            .await
            .reason,
        Some(Reason::Stale)
    );
    // A plan that omits a child.
    let root = fresh();
    let mut partial = media_tree("daily");
    partial.targets.pop();
    assert_eq!(
        take(&root, Some(&media()), partial).await.reason,
        Some(Reason::Stale)
    );
    // Someone took the name over SSH.
    let root = fresh();
    root.set(tree.clone(), listing(&["tank/media/photos@daily"]));
    assert_eq!(
        take(&root, Some(&media()), media_tree("daily"))
            .await
            .reason,
        Some(Reason::Exists)
    );
    // The granted root itself was replaced.
    let root = fresh();
    root.edit(Query::DatasetList, |doc| {
        doc["datasets"]["tank/media"]["properties"]["guid"]["value"] = json!("78");
    });
    assert_eq!(
        take(&root, Some(&media()), media_tree("daily"))
            .await
            .reason,
        Some(Reason::ScopeChanged)
    );
    // Without a snapshot reading there is no collision check.
    let root = fresh();
    root.set(tree.clone(), Run::Error(ReadError::Denied));
    assert_eq!(
        take(&root, Some(&media()), media_tree("daily"))
            .await
            .reason,
        Some(Reason::StatusFailed)
    );
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn failed_or_unconfirmed_snapshots_are_never_reported_as_done() {
    let tree = Query::SnapshotTree("tank/media".into());
    // OpenZFS refused; nothing appeared.
    let mut root = Fake::inventory(&["idle"]);
    root.command = Run::Error(ReadError::CommandFailed);
    root.set(tree.clone(), listing(&[]));
    let failed = take(&root, Some(&media()), media_tree("daily")).await;
    assert_eq!(failed.reason, Some(Reason::CommandFailed));
    assert_eq!(failed.created, Some(Default::default()));
    assert_eq!(root.commands().len(), 1);
    // Success, but only one of two snapshots is visible.
    let root = Fake::inventory(&["idle"]);
    root.set(tree.clone(), listing(&[]));
    root.after_zfs
        .lock()
        .unwrap()
        .insert(tree.clone(), listing(&["tank/media@daily"]));
    let partial = take(&root, Some(&media()), media_tree("daily")).await;
    assert_eq!(partial.reason, Some(Reason::Unverified));
    assert_eq!(partial.created.unwrap().len(), 1);
    // Success, but the reading afterwards failed.
    let root = Fake::inventory(&["idle"]);
    root.set(tree.clone(), listing(&[]));
    root.after_zfs
        .lock()
        .unwrap()
        .insert(tree, Run::Error(ReadError::TimedOut));
    let unread = take(&root, Some(&media()), media_tree("daily")).await;
    assert_eq!(unread.reason, Some(Reason::Unverified));
    assert!(unread.created.is_none());
    assert_eq!(root.commands().len(), 1, "never retried");
}

#[tokio::test]
async fn oversized_plans_are_detected_before_sending_and_refused_on_the_socket() {
    let small = DatasetRequest::snapshot(media(), media_tree("daily"));
    assert!(helper::fits(&small));
    let mut big = media_tree("daily");
    big.targets = (0..60)
        .map(|i| target(&format!("tank/media/{i:0>40}"), "1"))
        .collect();
    let big = DatasetRequest::snapshot(media(), big);
    assert!(!helper::fits(&big));

    let scratch = Scratch::new();
    let listen = Listen {
        datasets: Some(media()),
        ..scratch.listen(own_uid())
    };
    let (mut ours, theirs) = tokio::net::UnixStream::pair().unwrap();
    let mut body = serde_json::to_vec(&big).unwrap();
    body.push(b'\n');
    // The helper stops reading at the limit; Linux then resets the client's
    // connection, so `serve` must check `fits` before sending.
    let writer = tokio::spawn(async move {
        let _ = tokio::io::AsyncWriteExt::write_all(&mut ours, &body).await;
    });
    let root = Fake::inventory(&["idle"]);
    let entry = helper::answer(&root, &listen, theirs).await.unwrap();
    assert_eq!(entry, "refused unreadable request");
    writer.await.unwrap();
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn the_snapshot_log_names_the_validated_dataset_and_count() {
    let scratch = Scratch::new();
    let listen = Listen {
        datasets: Some(media()),
        ..scratch.listen(own_uid())
    };
    let root = Fake::inventory(&["idle"]);
    let tree = Query::SnapshotTree("tank/media".into());
    root.set(tree.clone(), listing(&[]));
    root.after_zfs.lock().unwrap().insert(
        tree,
        listing(&["tank/media@daily", "tank/media/photos@daily"]),
    );
    let (mut ours, theirs) = tokio::net::UnixStream::pair().unwrap();
    let mut body =
        serde_json::to_vec(&DatasetRequest::snapshot(media(), media_tree("daily"))).unwrap();
    body.push(b'\n');
    tokio::io::AsyncWriteExt::write_all(&mut ours, &body)
        .await
        .unwrap();
    let entry = helper::answer(&root, &listen, theirs).await.unwrap();
    assert!(
        entry.ends_with("op=dataset.snapshot dataset=tank/media targets=2 result=done"),
        "{entry}"
    );
}

fn settable_now(root: &Fake) -> std::collections::BTreeMap<String, zfsui::dataset::Settable> {
    let reading = root.readings.lock().unwrap()[&Query::Settable].clone();
    zfsui::dataset::settable(reading.capture()).unwrap()
}

fn plan(root: &Fake, dataset: &str, setting: Setting, value: Option<&str>) -> PropertyChange {
    PropertyChange::plan(&settable_now(root), dataset, setting, value).unwrap()
}

/// Root's settable reading after the next `zfs` command.
fn after(root: &Fake, edit: impl FnOnce(&mut serde_json::Value)) {
    let Run::Success { stdout, .. } = root.readings.lock().unwrap()[&Query::Settable].clone()
    else {
        panic!()
    };
    let mut doc = serde_json::from_slice(&stdout).unwrap();
    edit(&mut doc);
    root.after_zfs.lock().unwrap().insert(
        Query::Settable,
        common::ok(&serde_json::to_vec(&doc).unwrap()),
    );
}

async fn change(root: &Fake, grant: &Grant, plan: PropertyChange) -> Response {
    let body = serde_json::to_vec(&DatasetRequest::property(grant.clone(), plan)).unwrap();
    helper::handle(root, false, Some(grant), &body).await
}

#[tokio::test]
async fn overriding_an_inherited_value_runs_one_set_and_verifies_the_local_source() {
    let root = Fake::inventory(&["idle"]);
    let change_plan = plan(&root, "tank/media", Setting::Compression, Some("zstd"));
    // The parent supplies the value; the child inherits through the target.
    let names: Vec<_> = change_plan.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["tank", "tank/media", "tank/media/photos"]);
    after(&root, |doc| {
        set_source(doc, "tank/media", "compression", "zstd", "LOCAL", "-");
        set_source(
            doc,
            "tank/media/photos",
            "compression",
            "zstd",
            "INHERITED",
            "tank/media",
        );
    });
    let response = change(&root, &media(), change_plan).await;
    assert!(response.ok, "{response:?}");
    assert_eq!(
        root.commands(),
        [["set", "--", "compression=zstd", "tank/media"]]
    );
    let rows = response.rows.unwrap();
    assert_eq!(rows[2].source, Source::Inherited("tank/media".into()));
}

#[tokio::test]
async fn returning_to_inheritance_expects_the_nearest_local_ancestor_or_the_default() {
    // compression: tank/media goes back to the lz4 set on tank.
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media", "compression", "zstd", "LOCAL", "-")
    });
    let inherit = plan(&root, "tank/media", Setting::Compression, None);
    assert_eq!(
        inherit.expected(),
        (Some("lz4".into()), Source::Inherited("tank".into()))
    );
    after(&root, |doc| {
        set_source(doc, "tank/media", "compression", "lz4", "INHERITED", "tank")
    });
    let response = change(&root, &media(), inherit).await;
    assert!(response.ok, "{response:?}");
    assert_eq!(
        root.commands(),
        [["inherit", "--", "compression", "tank/media"]]
    );

    // atime: no ancestor sets it, so only the default source is certain.
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank", "atime", "off", "LOCAL", "-")
    });
    let inherit = plan(&root, "tank", Setting::Atime, None);
    assert_eq!(inherit.expected(), (None, Source::Default));
    after(&root, |doc| {
        set_source(doc, "tank", "atime", "on", "DEFAULT", "-")
    });
    assert!(change(&root, &whole_tank(), inherit).await.ok);

    // Reported as still local: not verified, and never retried.
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media", "atime", "off", "LOCAL", "-")
    });
    let inherit = plan(&root, "tank/media", Setting::Atime, None);
    after(&root, |_| {});
    let response = change(&root, &media(), inherit).await;
    assert_eq!(response.reason, Some(Reason::Unverified));
    assert_eq!(root.commands().len(), 1);
}

#[tokio::test]
async fn clearing_a_limit_expects_a_local_zero_not_the_default() {
    let root = Fake::inventory(&["idle"]);
    let clear = plan(&root, "tank/media", Setting::Quota, Some("none"));
    after(&root, |doc| {
        set_source(doc, "tank/media", "quota", "0", "LOCAL", "-")
    });
    let response = change(&root, &media(), clear.clone()).await;
    assert!(response.ok, "{response:?}");
    assert_eq!(root.commands(), [["set", "--", "quota=none", "tank/media"]]);

    let root = Fake::inventory(&["idle"]);
    after(&root, |doc| {
        set_source(doc, "tank/media", "quota", "0", "DEFAULT", "-")
    });
    assert_eq!(
        change(&root, &media(), clear).await.reason,
        Some(Reason::Unverified)
    );
    // A reservation on a volume is allowed; quota there is not offered.
    let root = Fake::inventory(&["idle"]);
    let reserve = plan(&root, "tank/volume", Setting::Reservation, Some("8388608"));
    after(&root, |doc| {
        set_source(doc, "tank/volume", "reservation", "8388608", "LOCAL", "-")
    });
    assert!(change(&root, &whole_tank(), reserve).await.ok);
    assert_eq!(
        root.commands(),
        [["set", "--", "reservation=8388608", "tank/volume"]]
    );
}

#[tokio::test]
async fn unsupported_targets_values_and_inheritance_are_never_planned() {
    let root = Fake::inventory(&["idle"]);
    let settable = settable_now(&root);
    for (dataset, setting, value) in [
        ("tank/volume", Setting::Atime, Some("off")),
        ("tank/volume", Setting::Recordsize, Some("4096")),
        ("tank/volume", Setting::Quota, Some("16777216")),
        ("tank/media", Setting::Quota, None),
        ("tank/media", Setting::Reservation, None),
        ("tank/media", Setting::Compression, Some("gzip")),
        ("tank/media", Setting::Recordsize, Some("12345")),
        ("tank/media", Setting::Quota, Some("0")),
        ("tank/missing", Setting::Atime, Some("off")),
        ("-o", Setting::Atime, Some("off")),
    ] {
        assert!(
            PropertyChange::plan(&settable, dataset, setting, value).is_none(),
            "{dataset} {setting:?} {value:?}"
        );
    }
}

#[tokio::test]
async fn property_plans_that_are_stale_ambiguous_or_unsupported_run_nothing() {
    let fresh = || Fake::inventory(&["idle"]);
    let zstd = |root: &Fake| plan(root, "tank/media", Setting::Compression, Some("zstd"));

    // The ancestor's value changed after review.
    let root = fresh();
    let reviewed = zstd(&root);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank", "compression", "zstd", "LOCAL", "-")
    });
    assert_eq!(
        change(&root, &media(), reviewed).await.reason,
        Some(Reason::Stale)
    );
    // Only a descendant's source changed; the value is the same.
    let root = fresh();
    let reviewed = zstd(&root);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media/photos", "compression", "lz4", "LOCAL", "-")
    });
    assert_eq!(
        change(&root, &media(), reviewed).await.reason,
        Some(Reason::Stale)
    );
    // A forged row for a property the volume does not have.
    let root = fresh();
    let mut forged = plan(&root, "tank/volume", Setting::Compression, Some("zstd"));
    forged.setting = Setting::Atime;
    forged.value = Some("off".into());
    assert_eq!(
        change(&root, &whole_tank(), forged).await.reason,
        Some(Reason::Stale)
    );
    // A received value somewhere in the chain.
    let root = fresh();
    root.edit(Query::Settable, |doc| {
        set_source(
            doc,
            "tank/media/photos",
            "compression",
            "lz4",
            "RECEIVED",
            "-",
        )
    });
    assert_eq!(
        change(&root, &media(), zstd(&root)).await.reason,
        Some(Reason::Unsupported)
    );
    // Nothing to change.
    let root = fresh();
    let same = plan(&root, "tank/media", Setting::Quota, Some("134217728"));
    assert_eq!(
        change(&root, &media(), same).await.reason,
        Some(Reason::NotAllowed)
    );
    let inherited = plan(&root, "tank/media", Setting::Compression, None);
    assert_eq!(
        change(&root, &media(), inherited).await.reason,
        Some(Reason::NotAllowed)
    );
    // Features are never enabled for a plan.
    let root = fresh();
    root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["feature@zstd_compress"]["value"] = json!("disabled");
    });
    assert_eq!(
        change(&root, &media(), zstd(&root)).await.reason,
        Some(Reason::Unsupported)
    );
    let root = fresh();
    root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["feature@large_blocks"]["value"] = json!("disabled");
    });
    let large = plan(&root, "tank/media", Setting::Recordsize, Some("1048576"));
    assert_eq!(
        change(&root, &media(), large).await.reason,
        Some(Reason::Unsupported)
    );
    for limit in [None, Some(524_288)] {
        let mut root = fresh();
        root.max_recordsize = limit;
        let large = plan(&root, "tank/media", Setting::Recordsize, Some("1048576"));
        assert_eq!(
            change(&root, &media(), large).await.reason,
            Some(Reason::Unsupported)
        );
    }
    let root = fresh();
    root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["readonly"]["value"] = json!("on");
    });
    assert_eq!(
        change(&root, &media(), zstd(&root)).await.reason,
        Some(Reason::Unsupported)
    );
    // Outside the grant, under another grant, or malformed.
    let root = fresh();
    let parent = plan(&root, "tank", Setting::Atime, Some("off"));
    assert_eq!(
        change(&root, &media(), parent).await.reason,
        Some(Reason::NotGranted)
    );
    let body = serde_json::to_vec(&DatasetRequest::property(whole_tank(), zstd(&root))).unwrap();
    let other = helper::handle(&root, false, Some(&media()), &body).await;
    assert_eq!(other.reason, Some(Reason::NotGranted));
    let mut bad = zstd(&root);
    bad.value = Some("gzip-9".into());
    assert_eq!(
        change(&root, &media(), bad).await.reason,
        Some(Reason::BadRequest)
    );
    let mut flag = zstd(&root);
    flag.dataset = "-r".into();
    assert_eq!(
        change(&root, &media(), flag).await.reason,
        Some(Reason::BadRequest)
    );
    root.set(Query::Settable, Run::Error(ReadError::Denied));
    assert_eq!(
        change(&root, &media(), zstd(&fresh())).await.reason,
        Some(Reason::StatusFailed)
    );
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_native_refusal_reports_the_rows_without_success() {
    let mut root = Fake::inventory(&["idle"]);
    root.command = Run::Error(ReadError::CommandFailed);
    let reserve = plan(
        &root,
        "tank/media",
        Setting::Reservation,
        Some("2147483648"),
    );
    let response = change(&root, &media(), reserve).await;
    assert_eq!(response.reason, Some(Reason::CommandFailed));
    assert_eq!(response.rows.unwrap()[1].value, "0");
    assert_eq!(root.commands().len(), 1);
}

#[tokio::test]
async fn access_time_and_record_size_are_verified_like_any_local_value() {
    for (setting, value) in [(Setting::Atime, "off"), (Setting::Recordsize, "1048576")] {
        let root = Fake::inventory(&["idle"]);
        let reviewed = plan(&root, "tank/media", setting, Some(value));
        after(&root, |doc| {
            set_source(doc, "tank/media", setting.name(), value, "LOCAL", "-")
        });
        let response = change(&root, &media(), reviewed).await;
        assert!(response.ok, "{setting:?}: {response:?}");
        assert_eq!(
            root.commands(),
            [vec![
                "set".to_owned(),
                "--".into(),
                format!("{}={value}", setting.name()),
                "tank/media".into()
            ]]
        );
    }
}

fn films(properties: &[(Setting, &str)]) -> zfsui::change::Create {
    let mut plan = zfsui::change::Create {
        inherited: Vec::new(),
        parent: target("tank/media", "11342623268545973122"),
        name: "tank/media/films".into(),
        volume: None,
        properties: properties
            .iter()
            .map(|(s, v)| (*s, (*v).to_owned()))
            .collect(),
    };
    let parent = &settable_now(&Fake::inventory(&["idle"]))["tank/media"];
    plan.inherited = plan.inheritance(parent).unwrap();
    plan
}

async fn make(root: &Fake, grant: &Grant, plan: zfsui::change::Create) -> Response {
    let body = serde_json::to_vec(&DatasetRequest::create(grant.clone(), plan)).unwrap();
    helper::handle(root, false, Some(grant), &body).await
}

/// Root's readings after `zfs create` added `name` as a copy of `tank/media/photos`.
fn created(root: &Fake, name: &str, edit: impl Fn(&mut serde_json::Value)) {
    let mut readings = Vec::new();
    for query in [Query::DatasetList, Query::Settable] {
        let Run::Success { stdout, .. } = root.readings.lock().unwrap()[&query].clone() else {
            panic!()
        };
        let mut doc: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
        let mut record = doc["datasets"]["tank/media/photos"].clone();
        record["name"] = json!(name);
        record["properties"]["guid"]["value"] = json!("4242");
        doc["datasets"][name] = record;
        if query == Query::Settable {
            edit(&mut doc);
        }
        readings.push((query, common::ok(&serde_json::to_vec(&doc).unwrap())));
    }
    root.after_zfs.lock().unwrap().extend(readings);
}

#[tokio::test]
async fn a_filesystem_is_created_with_only_its_explicit_values() {
    let root = Fake::inventory(&["idle"]);
    let plan = films(&[(Setting::Atime, "off"), (Setting::Recordsize, "1048576")]);
    created(&root, "tank/media/films", |doc| {
        set_source(doc, "tank/media/films", "atime", "off", "LOCAL", "-");
        set_source(
            doc,
            "tank/media/films",
            "recordsize",
            "1048576",
            "LOCAL",
            "-",
        );
    });
    let response = make(&root, &media(), plan.clone()).await;
    assert!(response.ok, "{response:?}");
    assert_eq!(
        root.commands(),
        [[
            "create",
            "-o",
            "atime=off",
            "-o",
            "recordsize=1048576",
            "--",
            "tank/media/films"
        ]]
    );
    // The same command reported back without the local values is unverified.
    let root = Fake::inventory(&["idle"]);
    created(&root, "tank/media/films", |_| {});
    assert_eq!(
        make(&root, &media(), plan).await.reason,
        Some(Reason::Unverified)
    );
}

#[tokio::test]
async fn create_plans_outside_the_grant_occupied_or_malformed_run_nothing() {
    let root = Fake::inventory(&["idle"]);
    let mut taken = films(&[]);
    taken.name = "tank/media/photos".into();
    let mut grandchild = films(&[]);
    grandchild.name = "tank/media/films/new".into();
    let mut outside = films(&[]);
    outside.parent = target("tank", "802567820450114399");
    outside.name = "tank/other".into();
    let mut replaced = films(&[]);
    replaced.parent.guid = "1".into();
    let mut volume_quota = films(&[(Setting::Quota, "1048576")]);
    volume_quota.volume = Some(zfsui::change::Volume {
        size: 16 << 20,
        block_size: Some(16 << 10),
    });
    let mut odd_size = films(&[]);
    odd_size.volume = Some(zfsui::change::Volume {
        size: (16 << 20) + 1,
        block_size: Some(16 << 10),
    });
    let mut option = films(&[]);
    option.name = "tank/media/-o".into();
    for (plan, reason) in [
        (taken, Reason::Exists),
        (grandchild, Reason::BadRequest),
        (outside, Reason::NotGranted),
        (replaced, Reason::Stale),
        (volume_quota, Reason::BadRequest),
        (odd_size, Reason::BadRequest),
        (films(&[(Setting::Quota, "none")]), Reason::BadRequest),
        (
            films(&[(Setting::Recordsize, "1048576"), (Setting::Atime, "off")]),
            Reason::BadRequest,
        ),
        (option, Reason::BadRequest),
    ] {
        let label = format!("{plan:?}");
        assert_eq!(
            make(&root, &media(), plan).await.reason,
            Some(reason),
            "{label}"
        );
    }
    root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["feature@zstd_compress"]["value"] = json!("disabled");
    });
    assert_eq!(
        make(&root, &media(), films(&[(Setting::Compression, "zstd")]))
            .await
            .reason,
        Some(Reason::Unsupported)
    );
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn create_checks_the_grant_and_key_status_even_without_serve() {
    let root = Fake::inventory(&["idle"]);
    let grant = media();
    let body = serde_json::to_vec(&DatasetRequest::create(grant.clone(), films(&[]))).unwrap();
    for (read_only, active, expected) in [
        (true, Some(&grant), Reason::ReadOnly),
        (false, None, Reason::NotGranted),
        (false, Some(&whole_tank()), Reason::NotGranted),
    ] {
        assert_eq!(
            helper::handle(&root, read_only, active, &body).await.reason,
            Some(expected)
        );
    }
    root.edit(Query::DatasetProperties, |doc| {
        set_source(doc, "tank/media", "encryption", "aes-256-gcm", "LOCAL", "-");
        set_source(doc, "tank/media", "keystatus", "unavailable", "NONE", "-");
    });
    assert_eq!(
        make(&root, &grant, films(&[])).await.reason,
        Some(Reason::Unsupported)
    );
    root.set(Query::DatasetProperties, Run::Error(ReadError::Denied));
    assert_eq!(
        make(&root, &grant, films(&[])).await.reason,
        Some(Reason::StatusFailed)
    );
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_reset_removes_every_local_value_below_the_dataset() {
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media", "compression", "zstd", "LOCAL", "-");
        set_source(doc, "tank/media/photos", "compression", "off", "LOCAL", "-");
    });
    let reset =
        PropertyChange::reset(&settable_now(&root), "tank/media", Setting::Compression).unwrap();
    assert_eq!(
        reset
            .affected()
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["tank/media/photos"]
    );
    after(&root, |doc| {
        set_source(doc, "tank/media", "compression", "lz4", "INHERITED", "tank");
        set_source(
            doc,
            "tank/media/photos",
            "compression",
            "lz4",
            "INHERITED",
            "tank",
        );
    });
    let response = change(&root, &media(), reset.clone()).await;
    assert!(response.ok, "{response:?}");
    assert_eq!(
        root.commands(),
        [["inherit", "-r", "--", "compression", "tank/media"]]
    );
    // A descendant still local afterwards is not a verified reset.
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media", "compression", "zstd", "LOCAL", "-");
        set_source(doc, "tank/media/photos", "compression", "off", "LOCAL", "-");
    });
    after(&root, |doc| {
        set_source(doc, "tank/media", "compression", "lz4", "INHERITED", "tank");
    });
    assert_eq!(
        change(&root, &media(), reset).await.reason,
        Some(Reason::Unverified)
    );
    // Nothing local below: nothing to reset; quota is never reset.
    let plain = Fake::inventory(&["idle"]);
    let settable = settable_now(&plain);
    let nothing = PropertyChange::reset(&settable, "tank/media", Setting::Atime).unwrap();
    assert_eq!(
        change(&plain, &media(), nothing).await.reason,
        Some(Reason::NotAllowed)
    );
    assert!(PropertyChange::reset(&settable, "tank/media", Setting::Quota).is_none());
    let mut forged = PropertyChange::reset(&settable, "tank/media", Setting::Atime).unwrap();
    forged.value = Some("off".into());
    assert_eq!(
        change(&plain, &media(), forged).await.reason,
        Some(Reason::BadRequest)
    );
}
