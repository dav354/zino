//! The write helper's validation and socket, without root or ZFS.

mod accounts;
mod create;
mod keys;
mod mountpoint;
mod nfsd;
mod parameters;
mod people;
mod policies;
mod property;
mod reply;
mod samba;
mod schedules;
mod selftests;
mod shares;
mod snapshot;
mod socket;
mod upgrade;

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

use crate::common::helper::{
    Fake, Scratch, granted, listing, media, own_uid, set_source, usable, whole_tank,
};
use crate::common::{self, stage};
use serde_json::json;
use zino_core::change::{PropertyChange, Setting, Snapshot, Target};
use zino_core::dataset::Source;
use zino_core::maintenance::{Observed, Op, observe};
use zino_core::query::{Query, Run};
use zino_core::reason::Reason;
use zino_core::zpool::ReadError;
use zino_helper::{
    self as helper, DatasetOp, DatasetRequest, Grant, GrantError, Grants, Listen, Payload, Request,
    Response, Scope, StartError, Unreachable,
};

fn observed(name: &str) -> Observed {
    observe(stage(name).capture(), "tank").unwrap().unwrap()
}

fn line(request: &Request) -> Vec<u8> {
    serde_json::to_vec(request).unwrap()
}

async fn ask(root: &Fake, read_only: bool, body: &[u8]) -> Response {
    helper::handle(root, read_only, &granted(None), body).await
}

/// The answer to `scope` while `tank/media` cannot be used.
fn unavailable(reason: Reason) -> Payload {
    Payload::Scope(Scope {
        grants: vec![],
        unavailable: [("tank/media".into(), reason)].into(),
    })
}

async fn scope(root: &Fake, grant: Option<&Grant>) -> Response {
    let body = serde_json::to_vec(&DatasetRequest::scope()).unwrap();
    helper::handle(root, false, &granted(grant), &body).await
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
        let plain = helper::handle(&root, read_only, &granted(None), &body).await;
        assert!(plain.ok() && plain.payload == usable(&[]));
        assert_eq!(plain.read_only, read_only);
    }
    let granted = scope(&root, Some(&media())).await;
    assert!(granted.ok(), "{granted:?}");
    assert_eq!(granted.payload, usable(&[media()]));

    // Replaced under the same name.
    root.edit(Query::DatasetList, |doc| {
        doc["datasets"]["tank/media"]["properties"]["guid"]["value"] = json!("42");
    });
    assert_eq!(
        scope(&root, Some(&media())).await.payload,
        unavailable(Reason::ScopeChanged)
    );

    // Renamed away, then the pool re-created with another GUID.
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::DatasetList, |doc| {
        let datasets = doc["datasets"].as_object_mut().unwrap();
        let mut moved = datasets.remove("tank/media").unwrap();
        moved["name"] = json!("tank/media-old");
        datasets.insert("tank/media-old".into(), moved);
    });
    assert_eq!(
        scope(&root, Some(&media())).await.payload,
        unavailable(Reason::ScopeChanged)
    );
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::PoolList, |doc| {
        doc["pools"]["tank"]["pool_guid"] = json!("7");
        doc["pools"]["tank"]["properties"]["guid"]["value"] = json!("7");
    });
    assert_eq!(
        scope(&root, Some(&media())).await.payload,
        unavailable(Reason::ScopeChanged)
    );
    root.set(Query::DatasetList, Run::Error(ReadError::Denied));
    assert_eq!(
        scope(&root, Some(&media())).await.payload,
        unavailable(Reason::StatusFailed)
    );
    assert!(root.commands().is_empty());
}

/// Take a snapshot of `tank/media` under a grant with this GUID.
async fn snapshot_as(root: &Fake, grants: &Grants, guid: &str) -> Option<Reason> {
    let grant = Grant {
        guid: guid.into(),
        ..media()
    };
    let plan = Snapshot {
        dataset: grant.name.clone(),
        recursive: false,
        name: "daily".into(),
        targets: vec![snapshot::target(&grant.name, guid)],
    };
    let body = serde_json::to_vec(&DatasetRequest::new(grant, DatasetOp::Snapshot(plan))).unwrap();
    helper::handle(root, false, grants, &body).await.reason
}

#[tokio::test]
async fn a_missing_dataset_is_taken_up_once_and_never_replaced() {
    let root = Fake::inventory(&["idle"]);
    let complete = root.reading(&Query::DatasetList);
    let native = media().guid;
    let grants = Grants::new(&["tank".into(), "tank/media".into(), "backup".into()]);
    let gone = |reasons: &[(&str, Reason)]| -> BTreeMap<String, Reason> {
        let own = |&(name, reason): &(&str, Reason)| (name.to_owned(), reason);
        reasons.iter().map(own).collect()
    };
    let backup = ("backup", Reason::GrantMissing);

    // Nothing is bound while nothing can be read.
    root.set(Query::DatasetList, Run::Error(ReadError::Denied));
    let scope = grants.scope(&root).await;
    assert_eq!((scope.grants.len(), scope.unavailable.len()), (0, 3));

    root.set(Query::DatasetList, complete.clone());
    root.edit(Query::DatasetList, |doc| {
        doc["datasets"]
            .as_object_mut()
            .unwrap()
            .remove("tank/media");
    });
    let scope = grants.scope(&root).await;
    assert_eq!(scope.grants, [whole_tank()]);
    let missing = ("tank/media", Reason::GrantMissing);
    assert_eq!(scope.unavailable, gone(&[missing, backup]));
    assert_eq!(
        snapshot_as(&root, &grants, &native).await,
        Some(Reason::GrantMissing)
    );

    root.set(Query::DatasetList, complete.clone());
    let scope = grants.scope(&root).await;
    assert_eq!(scope.grants, [whole_tank(), media()]);
    assert_eq!(scope.unavailable, gone(&[backup]));

    // Another dataset gets the name.
    root.edit(Query::DatasetList, |doc| {
        doc["datasets"]["tank/media"]["properties"]["guid"]["value"] = json!("42");
    });
    let replaced = ("tank/media", Reason::ScopeChanged);
    for _ in 0..2 {
        let scope = grants.scope(&root).await;
        assert_eq!(scope.grants, [whole_tank()]);
        assert_eq!(scope.unavailable, gone(&[replaced, backup]));
    }
    for (guid, reason) in [("42", Reason::NotGranted), (&native, Reason::ScopeChanged)] {
        assert_eq!(snapshot_as(&root, &grants, guid).await, Some(reason));
    }
    assert!(root.commands().is_empty());

    // The former one comes back, for example with its pool.
    root.set(Query::DatasetList, complete);
    assert_eq!(grants.scope(&root).await.grants, [whole_tank(), media()]);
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
        // Only scope goes without a grant, and scope never carries one.
        (
            json!({"version": 2, "grant": media(), "op": "scope"}),
            Reason::BadRequest,
        ),
        (
            json!({"version": 2, "op": {"compare": {"from": "tank/media@a"}}}),
            Reason::BadRequest,
        ),
        (json!({"version": "2", "op": "scope"}), Reason::BadRequest),
        (json!([2, "scope"]), Reason::BadRequest),
        // A dataset operation sent as version 1.
        (
            json!({"version": 1, "op": "scope"}),
            Reason::UnknownOperation,
        ),
        (
            json!({"version": 99, "op": "scope"}),
            Reason::UnsupportedVersion,
        ),
    ] {
        let line = serde_json::to_vec(&body).unwrap();
        let response = helper::handle(&root, false, &granted(grant.as_ref()), &line).await;
        assert!(!response.ok(), "{body}");
        assert_eq!(response.reason, Some(reason), "{body}");
        assert_eq!(response.payload, Payload::None, "{body}");
    }
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn hello_reports_the_mode_and_runs_nothing() {
    let root = Fake::new(&["idle"]);
    for read_only in [false, true] {
        let response = ask(&root, read_only, &line(&Request::hello())).await;
        assert!(response.ok());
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
    let mut hello_with_guid = Request::hello();
    hello_with_guid.guid = Some(running.guid.clone());
    let mut hello_with_state = Request::hello();
    hello_with_state.expect = Some(running.clone());
    let mut future = Request::apply(Op::ScrubPause, "tank", running.clone());
    future.version = 99;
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
        (line(&hello_with_guid), Reason::BadRequest),
        (line(&hello_with_state), Reason::BadRequest),
        (line(&future), Reason::UnsupportedVersion),
        (line(&unknown), Reason::UnknownOperation),
        (line(&option), Reason::InvalidPool),
        (line(&no_expect), Reason::BadRequest),
    ];
    for (body, reason) in cases {
        let response = ask(&root, false, &body).await;
        assert!(!response.ok());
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
    assert!(response.ok(), "{response:?}");
    assert_eq!(root.commands(), [["scrub", "-p", "--", "tank"]]);
    assert_eq!(
        response.payload,
        Payload::Observed(observed("scrub-paused"))
    );
}

#[tokio::test]
async fn stale_wrong_and_disallowed_requests_are_refused_with_the_current_state() {
    // The scrub was paused over SSH after the plan was made.
    let root = Fake::new(&["scrub-paused"]);
    let stale = Request::apply(Op::ScrubPause, "tank", observed("scrub-running"));
    let response = ask(&root, false, &line(&stale)).await;
    assert_eq!(response.reason, Some(Reason::Stale));
    assert_eq!(
        response.payload,
        Payload::Observed(observed("scrub-paused"))
    );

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
    let failing = failing.saying("cannot scrub");
    let response = ask(&failing, false, &line(&request)).await;
    assert!(!response.ok());
    assert_eq!(response.reason, Some(Reason::CommandFailed));
    assert_eq!(
        response.payload,
        Payload::Observed(observed("scrub-running"))
    );
    assert_eq!(response.native.unwrap().text(), "cannot scrub");
    assert_eq!(failing.commands().len(), 1);
}

#[tokio::test]
async fn only_a_damaged_pool_takes_an_error_scrub() {
    let clean = Fake::new(&["idle"]);
    let request = Request::apply(Op::ScrubErrors, "tank", observed("idle"));
    let refused = ask(&clean, false, &line(&request)).await;
    assert_eq!(refused.reason, Some(Reason::NotAllowed));
    // The review saw errors that are gone by now.
    let mut expect = observed("idle");
    expect.damaged = true;
    let request = Request::apply(Op::ScrubErrors, "tank", expect.clone());
    let refused = ask(&clean, false, &line(&request)).await;
    assert_eq!(refused.reason, Some(Reason::Stale));
    assert!(clean.commands().is_empty());

    let Run::Success { stdout, stderr } = stage("idle") else {
        panic!("no reading")
    };
    let mut doc: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    doc["pools"]["tank"]["error_count"] = json!("35");
    let stdout = serde_json::to_vec(&doc).unwrap();
    let damaged = Fake::with(vec![Run::Success { stdout, stderr }]);
    let response = ask(&damaged, false, &line(&request)).await;
    assert!(response.ok(), "{response:?}");
    assert_eq!(response.payload, Payload::Observed(expect));
    assert_eq!(damaged.commands(), [["scrub", "-e", "--", "tank"]]);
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
        assert!(response.ok(), "{op:?}: {response:?}");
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
    assert!(hello.result.is_ok() && !hello.read_only);
    let second = scratch.listen(own_uid());
    assert!(matches!(
        helper::bind(&second),
        Err(StartError::AlreadyRunning)
    ));
    let mut pause = Request::apply(Op::ScrubPause, "tank", observed("scrub-running"));
    assert!(helper::call(&socket, &pause).await.unwrap().result.is_ok());
    pause.pool = Some("tank\nforged".into());
    pause.op = "forged\u{1b}[2J".into();
    assert!(helper::call(&socket, &pause).await.unwrap().result.is_err());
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
        grants: Grants::dataset(media()),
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
    assert_eq!(response.payload, usable(&[media()]));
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
    assert_eq!(*entry, format!("refused peer uid={me}"));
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

#[test]
fn slow_readings_end_comparisons_and_restores_but_never_other_changes() {
    use zino_core::dataset::{Compare, FileFacts, RestoreInput, RestorePlan};
    let input = RestoreInput {
        snapshot: "tank/media@daily".into(),
        path: "report.txt".into(),
        name: "restored.txt".into(),
    };
    let restore = RestorePlan {
        input: input.clone(),
        dataset_guid: 1,
        snapshot_guid: 1,
        file: FileFacts {
            bytes: 1,
            uid: 1000,
            gid: 1000,
            mode: 0o600,
            mtime: 0,
            mtime_ns: 0,
            inode: 1,
            directory_dev: 1,
            directory_inode: 1,
        },
    };
    let compare = Compare {
        from: "tank/media@daily".into(),
        to: None,
    };
    let snapshot = Snapshot {
        dataset: "tank/media".into(),
        name: "daily".into(),
        recursive: false,
        targets: vec![snapshot::target("tank/media", "1")],
    };
    for (op, seconds, reason) in [
        (DatasetOp::Compare(compare), 31, Reason::TimedOut),
        (DatasetOp::RestorePreview(input), 31, Reason::TimedOut),
        (
            DatasetOp::Restore(restore.clone()),
            111,
            Reason::RestoreTimeout,
        ),
        // Within its longer limit, a restore gets as far as its own checks.
        (DatasetOp::Restore(restore), 20, Reason::Stale),
        (DatasetOp::Snapshot(snapshot), 600, Reason::Stale),
    ] {
        let label = format!("{op:?}");
        let mut root = Fake::inventory(&["idle"]);
        root.read_time = std::time::Duration::from_secs(seconds);
        root.set(
            Query::Snapshots("tank/media".into()),
            listing(&["tank/media@daily"]),
        );
        let body = serde_json::to_vec(&DatasetRequest::new(media(), op)).unwrap();
        // Deadlines start from the real clock, so each case needs a fresh paused one.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap();
        let grants = granted(Some(&media()));
        let response = runtime.block_on(helper::handle(&root, false, &grants, &body));
        assert_eq!(response.reason, Some(reason), "{label}");
        assert!(root.commands().is_empty(), "{label}");
    }
}

#[tokio::test]
async fn every_refusal_says_whether_the_helper_is_read_only() {
    let root = Fake::inventory(&["idle"]);
    let unsupported = br#"{"version":9}"#;
    for read_only in [false, true] {
        for body in [&unsupported[..], b"no json"] {
            let response = ask(&root, read_only, body).await;
            assert!(!response.ok());
            assert_eq!(response.read_only, read_only);
        }
    }
}

#[tokio::test]
async fn smart_data_is_read_for_open_members_only() {
    let nas = common::nas::Nas::default();
    let ask = async |body: serde_json::Value, read_only: bool| {
        let body = serde_json::to_vec(&body).unwrap();
        helper::handle(&nas, read_only, &granted(None), &body).await
    };
    let of = |pool: &str, guid: &str| json!({"version": 3, "pool": pool, "guid": guid});
    for read_only in [false, true] {
        let answer = ask(of("demo-media", "3001"), read_only).await;
        assert!(answer.ok() && matches!(answer.payload, Payload::Smart(_)));
    }
    for (body, reason) in [
        // A mirror, a disk of another pool, a faulted disk and something that is no GUID.
        (of("demo-media", "2001"), Reason::IdentityChanged),
        (of("demo-media", "3005"), Reason::IdentityChanged),
        (of("demo-backup", "3006"), Reason::IdentityChanged),
        (of("demo-media", "/dev/sda"), Reason::IdentityChanged),
        (of("elsewhere", "3001"), Reason::UnknownPool),
        (of("--help", "3001"), Reason::InvalidPool),
        (
            json!({"version": 3, "pool": "demo-media", "guid": "3001", "path": "/dev/sda"}),
            Reason::BadRequest,
        ),
    ] {
        let answer = ask(body.clone(), false).await;
        assert_eq!(answer.reason, Some(reason), "{body}");
        assert_eq!(answer.payload, Payload::None);
    }
}
