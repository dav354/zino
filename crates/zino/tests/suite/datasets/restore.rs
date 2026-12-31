use std::sync::atomic::Ordering;

use super::*;
use zino_core::dataset::{FileFacts, RestoreInput, RestorePlan};
use zino_core::reason::Reason;
use zino_helper::{self as helper, DatasetOp, DatasetRequest, Restore};

const SNAPSHOT: &str = "tank/media/photos@daily";
const FORM: &str = "snapshot=tank/media/photos@daily&path=dir/report.txt&name=recovered.txt";

fn fixture() -> Lab {
    let lab = start(Helper::Granting(Some(media())));
    lab.edit(Query::DatasetList, |doc| {
        let props = &mut doc["datasets"]["tank/media/photos"]["properties"];
        props["mounted"]["value"] = json!("yes");
    });
    lab.root.set(
        Query::Snapshots("tank/media/photos".into()),
        listing(&[SNAPSHOT]),
    );
    *lab.root.restore_facts.lock().unwrap() = Ok(FileFacts {
        bytes: 13,
        uid: 1001,
        gid: 1001,
        mode: 0o640,
        mtime: 1600000000,
        mtime_ns: 123456789,
        inode: 9,
        directory_dev: 44,
        directory_inode: 12,
    });
    lab
}

fn input() -> RestoreInput {
    RestoreInput {
        snapshot: SNAPSHOT.into(),
        path: "dir/file".into(),
        name: "restored".into(),
    }
}

/// Send one operation straight to the helper.
async fn direct(lab: &Lab, op: DatasetOp) -> helper::Response {
    let body = serde_json::to_vec(&DatasetRequest::new(media(), op)).unwrap();
    helper::handle(lab.root.as_ref(), false, &granted(Some(&media())), &body).await
}

async fn reviewed(lab: &Lab) -> RestorePlan {
    let read = direct(lab, DatasetOp::RestorePreview(input())).await;
    match read.payload {
        helper::Payload::RestoreReview(review) => review.plan,
        _ => panic!("{read:?}"),
    }
}

#[tokio::test]
async fn restore_reviews_the_exact_target_and_publishes_only_once() {
    let lab = fixture();
    let cookie = session(&lab.router).await;
    let (status, page) = lab.post("/changes/restore", Some(&cookie), FORM).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    for expected in [
        "Target in the live filesystem: dir/recovered.txt",
        "Size: 13 B (13 bytes)",
        "1001:1001, mode 0640",
    ] {
        assert!(page.contains(expected), "{page}");
    }
    assert!(!page.contains("Native command") && lab.root.published.load(Ordering::SeqCst) == 0);
    let submit = format!("plan={}", plan_id(&page));
    let (status, answer) = lab.post("/changes/apply", Some(&cookie), &submit).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(answer.contains("verified 13 bytes"));
    let (status, _) = lab.post("/changes/apply", Some(&cookie), &submit).await;
    assert_eq!(status, StatusCode::GONE);
    assert_eq!(lab.root.published.load(Ordering::SeqCst), 1);
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn restore_refuses_stale_facts_and_a_destination_race() {
    for changed in [true, false] {
        let lab = fixture();
        let cookie = session(&lab.router).await;
        let (status, page) = lab.post("/changes/restore", Some(&cookie), FORM).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        if changed {
            lab.root
                .restore_facts
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .directory_inode += 1;
        } else {
            *lab.root.restore_error.lock().unwrap() = Some(Reason::DestinationExists);
        }
        let (status, answer) = lab
            .post(
                "/changes/apply",
                Some(&cookie),
                &format!("plan={}", plan_id(&page)),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert!(answer.contains(if changed {
            "changed after the preview"
        } else {
            "not overwritten"
        }));
        assert_eq!(lab.root.published.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn a_disconnected_socket_does_not_publish_before_or_after_staging() {
    disconnected(false).await;
    disconnected(true).await;
}

async fn disconnected(during_stage: bool) {
    use common::helper::{Scratch, own_uid};
    let lab = fixture();
    let grant = media();
    let preview = DatasetRequest::new(grant.clone(), DatasetOp::RestorePreview(input()));
    let read = helper::handle(
        lab.root.as_ref(),
        false,
        &granted(Some(&grant)),
        &serde_json::to_vec(&preview).unwrap(),
    )
    .await;
    let helper::Payload::RestoreReview(review) = read.payload else {
        panic!("{read:?}");
    };
    let apply = DatasetRequest::new(grant.clone(), DatasetOp::Restore(review.plan));
    let scratch = Scratch::new();
    let listen = Listen {
        grants: Grants::dataset(grant),
        ..scratch.listen(own_uid())
    };
    let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
    let mut body = serde_json::to_vec(&apply).unwrap();
    body.push(b'\n');
    tokio::io::AsyncWriteExt::write_all(&mut client, &body)
        .await
        .unwrap();
    let log = if during_stage {
        let (staging, staged) = tokio::sync::oneshot::channel();
        let (release, resume) = tokio::sync::oneshot::channel();
        *lab.root.restore_gate.lock().unwrap() = Some((staging, resume));
        let (log, ()) = tokio::join!(helper::answer(lab.root.as_ref(), &listen, server), async {
            tokio::time::timeout(std::time::Duration::from_secs(2), staged)
                .await
                .unwrap()
                .unwrap();
            drop(client);
            release.send(()).unwrap();
        });
        log
    } else {
        drop(client);
        helper::answer(lab.root.as_ref(), &listen, server).await
    }
    .unwrap();
    assert!(log.contains("result=restore_timeout"), "{log}");
    assert_eq!(lab.root.published.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_running_write_refuses_another_but_still_answers_reads() {
    let lab = fixture();
    let grant = media();
    let preview = DatasetRequest::new(grant.clone(), DatasetOp::RestorePreview(input()));
    let socket = lab.socket();
    let review = match helper::call(&socket, &preview).await.unwrap().evidence {
        helper::Payload::RestoreReview(review) => review,
        other => panic!("{other:?}"),
    };
    let (staging, staged) = tokio::sync::oneshot::channel();
    let (release, resume) = tokio::sync::oneshot::channel();
    *lab.root.restore_gate.lock().unwrap() = Some((staging, resume));
    let restore = DatasetRequest::new(grant.clone(), DatasetOp::Restore(review.plan));
    let first = tokio::spawn({
        let socket = socket.clone();
        async move { helper::call(&socket, &restore).await }
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), staged)
        .await
        .expect("the restore reached staging")
        .unwrap();

    let scope = helper::call(&socket, &DatasetRequest::scope())
        .await
        .unwrap();
    assert_eq!(scope.result, Ok(()), "reads are answered during a write");
    let compare = DatasetRequest::new(
        grant.clone(),
        DatasetOp::Compare(zino_core::dataset::Compare {
            from: SNAPSHOT.into(),
            to: None,
        }),
    );
    assert_ne!(
        helper::call(&socket, &compare).await.unwrap().result,
        Err(Reason::Busy)
    );
    let snapshot = zino_core::change::Snapshot {
        dataset: "tank/media".into(),
        recursive: false,
        name: "second".into(),
        targets: vec![zino_core::change::Target {
            name: "tank/media".into(),
            guid: grant.guid.clone(),
        }],
    };
    let second = DatasetRequest::new(grant, DatasetOp::Snapshot(snapshot));
    let refused = helper::call(&socket, &second).await.unwrap();
    assert_eq!(refused.result, Err(Reason::Busy));
    assert!(lab.root.commands().is_empty(), "the second write never ran");

    release.send(()).unwrap();
    let done = first.await.unwrap().unwrap();
    assert_eq!(done.result, Ok(()));
    assert_eq!(lab.root.published.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_target_directory_the_operator_cannot_write_gets_no_plan() {
    let lab = fixture();
    *lab.root.restore_facts.lock().unwrap() = Err(Reason::TargetNotWritable);
    let cookie = session(&lab.router).await;
    let (status, page) = lab.post("/changes/restore", Some(&cookie), FORM).await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert_eq!(reason(&page), "target_not_writable");
    assert!(!page.contains(r#"name="plan""#));
    assert_eq!(lab.root.published.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_restore_needs_room_for_the_whole_file() {
    let lab = fixture();
    let plan = reviewed(&lab).await;
    for (available, reason) in [("13", None), ("12", Some(Reason::NoSpace))] {
        lab.root.edit(Query::DatasetList, |doc| {
            let props = &mut doc["datasets"]["tank/media/photos"]["properties"];
            props["available"]["value"] = json!(available);
        });
        for op in [
            DatasetOp::RestorePreview(input()),
            DatasetOp::Restore(plan.clone()),
        ] {
            let label = format!("{available} bytes for {op:?}");
            assert_eq!(direct(&lab, op).await.reason, reason, "{label}");
        }
    }
    assert_eq!(lab.root.published.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_restore_is_stale_once_its_dataset_or_snapshot_was_replaced() {
    let lab = fixture();
    let plan = reviewed(&lab).await;
    let mut dataset = plan.clone();
    dataset.dataset_guid += 1;
    let mut snapshot = plan;
    snapshot.snapshot_guid += 1;
    for replaced in [dataset, snapshot] {
        let response = direct(&lab, DatasetOp::Restore(replaced)).await;
        assert_eq!(response.reason, Some(Reason::Stale));
    }
    assert_eq!(lab.root.published.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_service_restores_only_with_a_grant_of_its_own() {
    for (restore, refused) in [
        (Restore::AsPeer, None),
        (Restore::Refused, Some(Reason::RestoreNotGranted)),
        (Restore::Granted, None),
    ] {
        let lab = fixture();
        let plan = reviewed(&lab).await;
        let grants = granted(Some(&media())).with_restore(restore);
        for op in [DatasetOp::RestorePreview(input()), DatasetOp::Restore(plan)] {
            let request = DatasetRequest::new(media(), op);
            let body = serde_json::to_vec(&request).unwrap();
            let answer = helper::handle(lab.root.as_ref(), false, &grants, &body).await;
            assert_eq!(answer.reason, refused, "{restore:?}");
        }
        // Its own right counts only where the peer is the person.
        let asked: Vec<_> = lab
            .root
            .restorers
            .lock()
            .unwrap()
            .drain(..)
            .skip(1)
            .collect();
        let expected = match restore {
            Restore::AsPeer => vec![true, true],
            Restore::Refused => vec![],
            Restore::Granted => vec![false, false],
        };
        assert_eq!(asked, expected, "{restore:?}");
        let published = lab.root.published.load(Ordering::SeqCst);
        assert_eq!(published, u32::from(refused.is_none()));
    }
}

#[tokio::test]
async fn a_refused_restore_returns_to_its_filled_form() {
    let lab = fixture();
    let cookie = session(&lab.router).await;
    let address = format!("/changes/restore?snapshot={SNAPSHOT}");
    let (status, form) = text(&lab.router, &address, Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK, "{form}");
    let form = |path: &str| format!("snapshot={SNAPSHOT}&path={path}&name=old.txt");
    let entered = |page: &str, path: &str| {
        for value in [path, "old.txt"] {
            assert!(page.contains(&format!(r#"value="{value}""#)), "{page}");
        }
        assert!(!page.contains(r#"name="plan""#));
    };
    for (path, why) in [
        ("/etc/passwd", "This path is not in the dataset"),
        ("dir/../x", "the path of one file"),
    ] {
        let (status, page) = lab
            .post("/changes/restore", Some(&cookie), &form(path))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(page.contains(why), "{page}");
        entered(&page, path);
    }
    *lab.root.restore_facts.lock().unwrap() = Err(Reason::SourceMissing);
    let (status, page) = lab
        .post("/changes/restore", Some(&cookie), &form("dir/none"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&page), "source_missing");
    assert!(page.contains("has no file at this path"), "{page}");
    entered(&page, "dir/none");
}

#[tokio::test]
async fn a_full_path_and_no_name_are_enough() {
    let lab = fixture();
    let cookie = session(&lab.router).await;
    let form = format!("snapshot={SNAPSHOT}&path=/mnt/media/photos/dir/report.txt&name=");
    let (status, page) = lab.post("/changes/restore", Some(&cookie), &form).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(
        page.contains("Target in the live filesystem: dir/report ("),
        "{page}"
    );
    // The way back shows what the helper got.
    assert!(
        page.contains(r#"name="path" value="dir/report.txt""#),
        "{page}"
    );
}
