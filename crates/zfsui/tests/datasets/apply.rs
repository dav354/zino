use super::*;

#[tokio::test]
async fn a_change_after_the_preview_stops_the_plan_in_serve() {
    let lab = start(Helper::Granting(Some(media())));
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
    let lab = start(Helper::Granting(Some(media())));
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
    let lab = start(Helper::Granting(Some(media())));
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
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let (_, page) = lab
        .post("/changes/snapshot", Some(&cookie), SNAPSHOT_TREE)
        .await;
    let body = format!("plan={}", plan_id(&page));
    let mut lab = lab;
    lab.stop_helper().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let (status, page) = lab.post("/changes/apply", Some(&cookie), &body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{page}");
    assert!(page.contains("No helper is running for your account. Nothing ran."));
    assert!(!page.contains("Done:"));
}

#[tokio::test]
async fn an_unconfirmed_change_tells_the_operator_to_check_first() {
    let lab = start(Helper::Granting(Some(media())));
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
    let mut lab = start(Helper::Granting(Some(media())));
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
                grants: Grants::dataset(Grant {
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
            grants: Grants::dataset(media()),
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
