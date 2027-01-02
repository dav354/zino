use super::*;

const CREATED: u64 = 1_798_051_366;

pub(super) fn target(name: &str, guid: &str) -> Target {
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
    let body =
        serde_json::to_vec(&DatasetRequest::new(media(), DatasetOp::Snapshot(plan))).unwrap();
    helper::handle(root, false, &granted(grant), &body).await
}

#[tokio::test]
async fn a_recursive_snapshot_runs_one_explicit_command_and_reads_back_every_name() {
    let root = Fake::inventory(&["idle"]);
    let tree = Query::SnapshotTree("tank/media".into());
    root.set(tree.clone(), listing(&["tank/media/photos@taken"]));
    root.after(
        tree,
        listing(&[
            "tank/media@daily",
            "tank/media/photos@daily",
            "tank/media/photos@taken",
        ]),
    );
    let response = take(&root, Some(&media()), media_tree("daily")).await;
    assert!(response.ok(), "{response:?}");
    assert_eq!(
        root.commands(),
        [[
            "snapshot",
            "--",
            "tank/media@daily",
            "tank/media/photos@daily"
        ]]
    );
    let Payload::Created(created) = response.payload else {
        panic!("nothing created: {response:?}")
    };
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
    root.after(own, listing(&["tank/media/photos@daily"]));
    let plan = Snapshot {
        dataset: "tank/media/photos".into(),
        recursive: false,
        name: "daily".into(),
        targets: vec![target("tank/media/photos", "8299729217290187709")],
    };
    let response = take(&root, Some(&media()), plan).await;
    assert!(response.ok(), "{response:?}");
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
        assert!(!response.ok(), "{label}");
        assert_eq!(response.reason, Some(reason), "{label}");
    }
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn read_only_helpers_and_unknown_fields_stop_a_valid_snapshot_plan() {
    let root = Fake::inventory(&["idle"]);
    // A read-only helper never has a grant, but refuses on its own too.
    let body = serde_json::to_vec(&DatasetRequest::new(
        media(),
        DatasetOp::Snapshot(media_tree("d")),
    ))
    .unwrap();
    let read_only = helper::handle(&root, true, &granted(Some(&media())), &body).await;
    assert_eq!(read_only.reason, Some(Reason::ReadOnly));
    // Unknown fields inside the plan are not ignored.
    let mut doc: serde_json::Value = serde_json::from_slice(&body).unwrap();
    doc["op"]["snapshot"]["flags"] = json!(["-r"]);
    let extra = helper::handle(
        &root,
        false,
        &granted(Some(&media())),
        &serde_json::to_vec(&doc).unwrap(),
    )
    .await;
    assert_eq!(extra.reason, Some(Reason::BadRequest));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_changed_subtree_or_new_collision_stops_the_plan() {
    fn tree() -> Query {
        Query::SnapshotTree("tank/media".into())
    }
    fn replace(root: &Fake, dataset: &str) {
        root.edit(Query::DatasetList, |doc| {
            doc["datasets"][dataset]["properties"]["guid"]["value"] = json!("77");
        });
    }
    type Case = (&'static str, fn(&Fake), Reason);
    let cases: [Case; 5] = [
        (
            "a child was added after review",
            |root| {
                root.edit(Query::DatasetList, |doc| {
                    let mut child = doc["datasets"]["tank/media/photos"].clone();
                    child["name"] = json!("tank/media/new");
                    child["properties"]["guid"]["value"] = json!("77");
                    doc["datasets"]["tank/media/new"] = child;
                })
            },
            Reason::Stale,
        ),
        (
            "a child was replaced under the same name",
            |root| replace(root, "tank/media/photos"),
            Reason::Stale,
        ),
        (
            "someone took the name over SSH",
            |root| root.set(tree(), listing(&["tank/media/photos@daily"])),
            Reason::Exists,
        ),
        (
            "the granted root itself was replaced",
            |root| replace(root, "tank/media"),
            Reason::ScopeChanged,
        ),
        (
            "without a reading there is no collision check",
            |root| root.set(tree(), Run::Error(ReadError::Denied)),
            Reason::StatusFailed,
        ),
    ];
    for (case, later, reason) in cases {
        let root = Fake::inventory(&["idle"]);
        root.set(tree(), listing(&[]));
        later(&root);
        let response = take(&root, Some(&media()), media_tree("daily")).await;
        assert_eq!(response.reason, Some(reason), "{case}");
        assert!(root.commands().is_empty(), "{case}");
    }
    let root = Fake::inventory(&["idle"]);
    root.set(tree(), listing(&[]));
    let mut partial = media_tree("daily");
    partial.targets.pop();
    let response = take(&root, Some(&media()), partial).await;
    assert_eq!(response.reason, Some(Reason::Stale), "a child is missing");
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_read_only_pool_refuses_snapshots_before_any_command() {
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["readonly"]["value"] = json!("on");
    });
    let response = take(&root, Some(&media()), media_tree("daily")).await;
    assert_eq!(response.reason, Some(Reason::Unsupported));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn failed_or_unconfirmed_snapshots_are_never_reported_as_done() {
    let tree = Query::SnapshotTree("tank/media".into());
    // OpenZFS refused; nothing appeared.
    let root = Fake::inventory(&["idle"]).failing();
    root.set(tree.clone(), listing(&[]));
    let failed = take(&root, Some(&media()), media_tree("daily")).await;
    assert_eq!(failed.reason, Some(Reason::CommandFailed));
    assert_eq!(failed.payload, Payload::Created(Default::default()));
    assert_eq!(root.commands().len(), 1);
    // Success, but only one of two snapshots is visible.
    let root = Fake::inventory(&["idle"]);
    root.set(tree.clone(), listing(&[]));
    root.after(tree.clone(), listing(&["tank/media@daily"]));
    let partial = take(&root, Some(&media()), media_tree("daily")).await;
    assert_eq!(partial.reason, Some(Reason::Unverified));
    assert!(matches!(partial.payload, Payload::Created(found) if found.len() == 1));
    // Success, but the reading afterwards failed.
    let root = Fake::inventory(&["idle"]);
    root.set(tree.clone(), listing(&[]));
    root.after(tree, Run::Error(ReadError::TimedOut));
    let unread = take(&root, Some(&media()), media_tree("daily")).await;
    assert_eq!(unread.reason, Some(Reason::Unverified));
    assert_eq!(unread.payload, Payload::None);
    assert_eq!(root.commands().len(), 1, "never retried");
}

#[tokio::test]
async fn oversized_plans_are_detected_before_sending_and_refused_on_the_socket() {
    let small = DatasetRequest::new(media(), DatasetOp::Snapshot(media_tree("daily")));
    assert!(helper::fits(&small));
    let mut big = media_tree("daily");
    big.targets = (0..900)
        .map(|i| target(&format!("tank/media/{i:0>40}"), "1"))
        .collect();
    let big = DatasetRequest::new(media(), DatasetOp::Snapshot(big));
    assert!(!helper::fits(&big));

    let scratch = Scratch::new();
    let listen = Listen {
        grants: Grants::dataset(media()),
        ..scratch.listen(own_uid())
    };
    let (mut ours, theirs) = tokio::net::UnixStream::pair().unwrap();
    let mut body = serde_json::to_vec(&big).unwrap();
    body.push(b'\n');
    // Keep the peer open so refusal and a disconnected client are tested separately.
    tokio::io::AsyncWriteExt::write_all(&mut ours, &body)
        .await
        .unwrap();
    let root = Fake::inventory(&["idle"]);
    let entry = helper::answer(&root, &listen, theirs).await.unwrap();
    assert_eq!(&*entry, "refused unreadable request");
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn the_snapshot_log_names_the_validated_dataset_and_count() {
    let scratch = Scratch::new();
    let listen = Listen {
        grants: Grants::dataset(media()),
        ..scratch.listen(own_uid())
    };
    let root = Fake::inventory(&["idle"]);
    let tree = Query::SnapshotTree("tank/media".into());
    root.set(tree.clone(), listing(&[]));
    root.after(
        tree,
        listing(&["tank/media@daily", "tank/media/photos@daily"]),
    );
    let (mut ours, theirs) = tokio::net::UnixStream::pair().unwrap();
    let mut body = serde_json::to_vec(&DatasetRequest::new(
        media(),
        DatasetOp::Snapshot(media_tree("daily")),
    ))
    .unwrap();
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
