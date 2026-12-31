//! A socket peer can fail independently of the helper's command.

use super::*;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use zino_core::native::NativeText;
use zino_core::upgrade::UpgradePlan;
use zino_helper::{MAX_REQUEST, UpgradeOp, UpgradeRequest};

/// What `serve` makes of a peer that answers `request` with these bytes.
async fn answer<T: helper::Operation>(
    request: &T,
    body: &[u8],
) -> Result<helper::Reply<T::Evidence>, Unreachable> {
    let scratch = Scratch::new();
    let socket = scratch.0.join("reply.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let peer = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut line = Vec::new();
        BufReader::new(&mut stream)
            .read_until(b'\n', &mut line)
            .await
            .unwrap();
        stream.write_all(body).await.unwrap();
    };
    tokio::join!(peer, helper::call(&socket, request)).1
}

/// Whether `serve` believes each answer to `request`.
async fn believes<T: helper::Operation>(request: &T, answers: &[(&str, serde_json::Value, bool)]) {
    for (case, body, believed) in answers {
        let reply = answer(request, format!("{body}\n").as_bytes()).await;
        match reply {
            Ok(reply) => {
                assert!(believed, "{case}");
                assert_eq!(reply.result.is_ok(), body["reason"].is_null(), "{case}");
            }
            Err(why) => assert_eq!((why, *believed), (Unreachable::NoAnswer, false), "{case}"),
        }
    }
}

/// Snapshots of `tank/media` and its child.
fn snapshots() -> DatasetRequest {
    let targets = ["tank/media", "tank/media/photos"].map(|name| snapshot::target(name, "1"));
    DatasetRequest::new(
        media(),
        DatasetOp::Snapshot(Snapshot {
            dataset: "tank/media".into(),
            name: "s".into(),
            recursive: true,
            targets: targets.into(),
        }),
    )
}

fn both() -> serde_json::Value {
    json!({"read_only": false, "payload": {"created": {"tank/media@s": 1, "tank/media/photos@s": 1}}})
}

#[tokio::test]
async fn only_complete_matching_evidence_confirms_a_write() {
    let one = json!({"created": {"tank/media@s": 1}});
    let mut read_only = both();
    read_only["read_only"] = json!(true);
    let mut unknown_field = both();
    unknown_field["ok"] = json!(true);
    let mut two_payloads = both();
    two_payloads["payload"]["rows"] = json!([]);
    let mut other = both();
    other["payload"]["created"] = json!({"tank/media@s": 1, "tank/media@other": 1});
    let mut far_future = both();
    far_future["payload"]["created"]["tank/media@s"] = json!(253_402_300_800_u64);
    believes(
        &snapshots(),
        &[
            ("every planned snapshot", both(), true),
            ("no payload", json!({"read_only": false}), false),
            ("an unknown field", unknown_field, false),
            ("success from a read-only helper", read_only, false),
            ("a snapshot that was not planned", other, false),
            ("an impossible time", far_future, false),
            (
                "another kind",
                json!({"read_only": false, "payload": {"rows": []}}),
                false,
            ),
            ("two kinds", two_payloads, false),
            (
                "only one of two",
                json!({"read_only": false, "payload": one}),
                false,
            ),
            (
                "a failure that names what exists",
                json!({"read_only": false, "reason": "unverified", "payload": one}),
                true,
            ),
        ],
    )
    .await;
}

#[tokio::test]
async fn an_answer_ends_with_a_newline_within_the_limit() {
    let request = snapshots();
    let padded = |bytes: usize| format!("{}{}\n", both(), " ".repeat(bytes));
    let unfinished = both().to_string();
    for (case, body, read) in [
        ("a long answer", padded(MAX_REQUEST - 1024), true),
        (
            "one above the limit",
            padded(MAX_REQUEST + 4 * NativeText::MAX_BYTES),
            false,
        ),
        ("one cut off", unfinished, false),
    ] {
        assert_eq!(
            answer(&request, body.as_bytes()).await.is_ok(),
            read,
            "{case}"
        );
    }
}

#[tokio::test]
async fn a_scope_answer_names_its_grants_unless_it_is_refused() {
    believes(
        &DatasetRequest::scope(),
        &[
            (
                "no grants",
                json!({"read_only": true, "payload": {"scope": {"grants": [], "unavailable": {}}}}),
                true,
            ),
            ("success without grants", json!({"read_only": false}), false),
            (
                "a helper without dataset support",
                json!({"read_only": false, "reason": "unsupported_version"}),
                true,
            ),
            ("another kind", both(), false),
        ],
    )
    .await;
}

#[tokio::test]
async fn a_maintenance_answer_matches_what_was_asked() {
    let state = json!({"observed": observed("scrub-paused")});
    let state = |read_only: bool| json!({"read_only": read_only, "payload": state});
    let mut refused = state(true);
    refused["reason"] = json!("read_only");
    believes(
        &Request::hello(),
        &[
            ("a mode", json!({"read_only": true}), true),
            ("a pool nobody asked for", state(false), false),
        ],
    )
    .await;
    believes(
        &Request::apply(Op::ScrubPause, "tank", observed("scrub-running")),
        &[
            ("the new state", state(false), true),
            ("success from a read-only helper", state(true), false),
            ("a refusal from a read-only helper", refused, true),
            // A task can end before the helper reads it back.
            ("success without a state", json!({"read_only": false}), true),
            ("another kind", both(), false),
        ],
    )
    .await;
}

#[tokio::test]
async fn a_comparison_or_restore_is_believed_only_if_it_answers_the_request() {
    use zino_core::dataset::{Compare, FileFacts, RestoreInput, RestorePlan, RestoreReview};
    let done = |payload: serde_json::Value| json!({"read_only": false, "payload": payload});
    let refused = |payload: serde_json::Value| json!({"read_only": false, "reason": "stale", "payload": payload});

    let compare = Compare {
        from: "tank/media@daily".into(),
        to: None,
    };
    let changes = |total: u32, path: &str| json!({"comparison": {"total": total, "entries": [{"added": path}]}});
    believes(
        &DatasetRequest::new(media(), DatasetOp::Compare(compare)),
        &[
            ("one change", done(changes(1, "a")), true),
            ("more entries than changes", done(changes(0, "a")), false),
            (
                "a path outside the dataset",
                done(changes(1, "../a")),
                false,
            ),
            ("a refusal with changes", refused(changes(1, "a")), false),
        ],
    )
    .await;

    let input = RestoreInput {
        snapshot: "tank/media@daily".into(),
        path: "report.txt".into(),
        name: "restored.txt".into(),
    };
    let plan = RestorePlan {
        input: input.clone(),
        dataset_guid: 1,
        snapshot_guid: 1,
        file: FileFacts {
            bytes: 13,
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
    let review = |available_bytes: u64, edit: fn(&mut RestorePlan)| {
        let mut plan = plan.clone();
        edit(&mut plan);
        json!({"restore_review": RestoreReview { plan, available_bytes }})
    };
    believes(
        &DatasetRequest::new(media(), DatasetOp::RestorePreview(input)),
        &[
            ("a file that just fits", done(review(13, |_| ())), true),
            ("a file that does not fit", done(review(12, |_| ())), false),
            (
                "another file",
                done(review(13, |plan| plan.input.path = "other.txt".into())),
                false,
            ),
            (
                "a setuid file",
                done(review(13, |plan| plan.file.mode = 0o4755)),
                false,
            ),
            (
                "a refusal with a review",
                refused(review(13, |_| ())),
                false,
            ),
        ],
    )
    .await;
    believes(
        &DatasetRequest::new(media(), DatasetOp::Restore(plan)),
        &[
            ("the planned size", done(json!({"restored": 13})), true),
            ("another size", done(json!({"restored": 12})), false),
            (
                "a refusal with a size",
                refused(json!({"restored": 13})),
                false,
            ),
        ],
    )
    .await;
}

#[tokio::test]
async fn an_upgrade_answers_with_the_features_of_its_review() {
    let plan = UpgradePlan {
        pool: "tank".into(),
        guid: "1".into(),
        compatibility: "off".into(),
        enables: ["fast_dedup", "head_errlog"].map(str::to_owned).into(),
        at_once: vec![],
        release: None,
        boot: false,
        health: "ONLINE".into(),
        readonly: false,
        checkpoint: false,
    };
    let done = |names: &[&str]| json!({"read_only": false, "payload": {"upgraded": names}});
    let failed = |names: &[&str]| {
        let payload = json!({"upgraded": names});
        json!({"read_only": false, "reason": "command_failed", "payload": payload})
    };
    let both = ["fast_dedup", "head_errlog"];
    believes(
        &UpgradeRequest::new(UpgradeOp::Upgrade(Box::new(plan))),
        &[
            ("all of them", done(&both), true),
            ("a success with a part", done(&both[..1]), false),
            (
                "a success without a list",
                json!({"read_only": false}),
                false,
            ),
            ("a failure with a part", failed(&both[..1]), true),
            (
                "a failure with another one",
                failed(&["lz4_compress"]),
                false,
            ),
        ],
    )
    .await;
    let read_only = json!({"read_only": true});
    believes(
        &UpgradeRequest::new(UpgradeOp::MayUpgrade("tank".into())),
        &[
            ("allowed", json!({"read_only": false}), true),
            ("allowed in read-only mode", read_only, false),
            ("a list without an upgrade", done(&both), false),
        ],
    )
    .await;
}

/// How long `serve` waits for a peer that accepts `request` and stays silent.
async fn patience(request: &impl helper::Operation) -> u64 {
    let scratch = Scratch::new();
    let socket = scratch.0.join("reply.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let start = tokio::time::Instant::now();
    let silent = async {
        let _stream = listener.accept().await.unwrap();
        std::future::pending::<()>().await;
    };
    tokio::select! {
        () = silent => unreachable!(),
        reply = helper::call(&socket, request) => assert_eq!(reply.err(), Some(Unreachable::NoAnswer)),
    }
    start.elapsed().as_secs()
}

#[tokio::test(start_paused = true)]
async fn a_silent_helper_gets_longer_to_finish_a_write_than_to_read() {
    let pause = Request::apply(Op::ScrubPause, "tank", observed("scrub-running"));
    assert_eq!(patience(&Request::hello()).await, 40);
    assert_eq!(patience(&DatasetRequest::scope()).await, 40);
    assert_eq!(patience(&pause).await, 120);
    assert_eq!(patience(&snapshots()).await, 120);
}

#[tokio::test]
async fn a_disconnected_client_does_not_hide_the_operation_log() {
    let scratch = Scratch::new();
    let listen = scratch.listen(own_uid());
    let (mut client, stream) = tokio::net::UnixStream::pair().unwrap();
    client
        .write_all(b"{\"version\":1,\"op\":\"hello\"}\n")
        .await
        .unwrap();
    drop(client);
    let log = helper::answer(&Fake::new(&["idle"]), &listen, stream)
        .await
        .unwrap();
    assert!(
        log.ends_with("op=hello pool=? result=done reply=undelivered"),
        "{log}"
    );
}

#[tokio::test]
async fn only_a_failed_command_says_something() {
    let native = json!({"lines": ["cannot create snapshot", "no space"], "cut": true});
    let failed = json!({"read_only": false, "reason": "command_failed", "native": native});
    let mut done = both();
    done["native"] = native.clone();
    let mut more = failed.clone();
    more["native"]["path"] = json!("/etc/shadow");
    believes(
        &snapshots(),
        &[
            ("a failure and its text", failed.clone(), true),
            ("a success with a text", done, false),
            ("an unknown field", more, false),
        ],
    )
    .await;
    let reply = answer(&snapshots(), format!("{failed}\n").as_bytes()).await;
    let text = reply.unwrap().native.unwrap();
    assert_eq!(text.text(), "cannot create snapshot\nno space");
    assert!(text.cut);
}
