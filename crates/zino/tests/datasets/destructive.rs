use super::*;

const PHOTOS: &str = "tank/media/photos";
const LEAF: &str = "action=destroy_dataset&name=tank/media/photos";
const ROLLBACK: &str = "action=rollback&name=tank/media/photos@before";
const FIRST: &str = "tank/media/photos@before";
const LATER: &str = "tank/media/photos@later";

fn state(anchor: &str, recursive: bool) -> Query {
    Query::SnapshotState {
        anchor: anchor.into(),
        recursive,
    }
}

fn rows(names: &[&str]) -> Run {
    let Run::Success { stdout, stderr } = listing(names) else {
        unreachable!()
    };
    let mut doc: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    for (i, name) in names.iter().enumerate() {
        let row = &mut doc["datasets"][name];
        row["createtxg"] = json!((10 + i).to_string());
        for (prop, value) in [("clones", "-"), ("defer_destroy", "off"), ("userrefs", "0")] {
            row["properties"][prop] = native(value);
        }
    }
    Run::Success {
        stdout: serde_json::to_vec(&doc).unwrap(),
        stderr,
    }
}

fn native(value: &str) -> serde_json::Value {
    json!({"value":value,"source":{"type":"NONE","data":"-"}})
}

fn observation(lab: &Lab, query: Query, result: Run) {
    lab.root.set(query.clone(), result.clone());
    lab.recorder.replace(query, result);
}

fn marks(lab: &Lab, entries: &[(&str, u64)]) {
    let mut doc = json!({"output_version":{"command":"zfs list","vers_major":0,"vers_minor":1}, "datasets":{}});
    for (name, txg) in entries {
        let txg = txg.to_string();
        doc["datasets"][name] = json!({"name":name,"type":"BOOKMARK","pool":"tank","createtxg":txg,"properties":{"createtxg":native(&txg)}});
    }
    observation(
        lab,
        Query::Bookmarks(PHOTOS.into()),
        common::ok(&serde_json::to_vec(&doc).unwrap()),
    );
}

fn leaf() -> Lab {
    let lab = start(Helper::Granting(Some(media())));
    observation(&lab, state(PHOTOS, false), rows(&[FIRST, LATER]));
    marks(&lab, &[]);
    let listed = lab.root.reading(&Query::DatasetList);
    let Run::Success { stdout, .. } = listed else {
        unreachable!()
    };
    let doc: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    let guid = doc["datasets"][PHOTOS]["properties"]["guid"].clone();
    let origin = json!({"output_version":{"command":"zfs get","vers_major":0,"vers_minor":1}, "datasets":{PHOTOS:{"name":PHOTOS,"type":"FILESYSTEM","pool":"tank","properties":{"guid":guid,"origin":native("-")}}}});
    observation(
        &lab,
        Query::Origin(PHOTOS.into()),
        common::ok(&serde_json::to_vec(&origin).unwrap()),
    );
    dry(
        &lab,
        PHOTOS,
        true,
        format!("destroy\t{LATER}\ndestroy\t{FIRST}\ndestroy\t{PHOTOS}\n"),
    );
    lab
}

fn dry(lab: &Lab, target: &str, recursive: bool, result: String) {
    observation(
        lab,
        Query::DestroyPreview {
            target: target.into(),
            recursive,
        },
        common::ok(result.as_bytes()),
    );
}

async fn review(lab: &Lab, cookie: &str, body: &str) -> (StatusCode, String) {
    lab.post("/changes/destructive", Some(cookie), body).await
}

async fn apply(lab: &Lab, cookie: &str, page: &str, typed: &str) -> (StatusCode, String) {
    lab.post(
        "/changes/apply",
        Some(cookie),
        &format!("plan={}&confirm={typed}", plan_id(page)),
    )
    .await
}

#[tokio::test]
async fn destroy_requires_an_exact_confirmation_and_verifies_the_leaf_is_gone() {
    let lab = leaf();
    let cookie = session(&lab.router).await;
    let (status, page) = review(&lab, &cookie, LEAF).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    for expected in [
        "destroy -r -- tank/media/photos",
        "Remove snapshot: tank/media/photos@before",
        "Remove snapshot: tank/media/photos@later",
        "Type <code>tank/media/photos</code> to confirm",
    ] {
        assert!(page.contains(expected), "{page}");
    }
    let (_, fresh) = apply(&lab, &cookie, &page, "tank/media/photo").await;
    assert_ne!(plan_id(&page), plan_id(&fresh));
    assert_eq!(reason(&fresh), "name_mismatch");
    assert!(lab.root.commands().is_empty());
    let (status, _) = apply(&lab, &cookie, &page, PHOTOS).await;
    assert_eq!(status, StatusCode::GONE);

    let fake = Fake::inventory(&["idle"]);
    fake.edit(Query::DatasetList, |doc| {
        doc["datasets"].as_object_mut().unwrap().remove(PHOTOS);
    });
    lab.root
        .after(Query::DatasetList, fake.reading(&Query::DatasetList));
    let (status, page) = apply(&lab, &cookie, &fresh, PHOTOS).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(lab.root.commands(), [["destroy", "-r", "--", PHOTOS]]);
}

#[tokio::test]
async fn bookmarks_block_both_planning_and_apply_with_independent_readings() {
    let lab = leaf();
    let cookie = session(&lab.router).await;
    marks(&lab, &[("tank/media/photos#send", 12)]);
    for form in [LEAF, ROLLBACK] {
        let (status, page) = review(&lab, &cookie, form).await;
        assert_eq!(status, StatusCode::CONFLICT, "{page}");
        assert!(page.contains("Would remove replication bookmarks: tank/media/photos#send"));
        assert!(!page.contains("name=\"plan\""));
    }
    marks(&lab, &[("tank/media/photos#same", 10)]);
    let (status, page) = review(&lab, &cookie, ROLLBACK).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("rollback -r -- tank/media/photos@before"));
    assert!(page.contains("Remove snapshot: tank/media/photos@later"));
    let Run::Success { stdout, .. } = lab.root.reading(&Query::Bookmarks(PHOTOS.into())) else {
        unreachable!()
    };
    let mut new: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    new["datasets"]["tank/media/photos#same"]["createtxg"] = json!("12");
    new["datasets"]["tank/media/photos#same"]["properties"]["createtxg"] = native("12");
    // The helper must refuse a new bookmark or an unreadable query even if serve still sees the old state.
    for (reading, code) in [
        (common::ok(&serde_json::to_vec(&new).unwrap()), "stale"),
        (
            Run::Error(zino_core::zpool::ReadError::Denied),
            "status_failed",
        ),
    ] {
        let (_, page) = review(&lab, &cookie, ROLLBACK).await;
        lab.root.set(Query::Bookmarks(PHOTOS.into()), reading);
        let (status, page) = apply(&lab, &cookie, &page, FIRST).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(reason(&page), code);
    }
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn recursive_destroy_refuses_an_added_target_even_when_the_dry_run_agrees() {
    const FULL: &str = "tank/media@daily";
    const NEW: &str = "tank/media/photos@daily";
    let lab = leaf();
    let cookie = session(&lab.router).await;
    observation(&lab, state("tank/media", true), rows(&[FULL]));
    dry(&lab, FULL, true, format!("destroy\t{FULL}\nreclaim\t0\n"));
    let (status, page) = review(
        &lab,
        &cookie,
        "action=destroy_snapshot&name=tank/media@daily&recursive=on",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    lab.root.set(state("tank/media", true), rows(&[FULL, NEW]));
    lab.root.set(
        Query::DestroyPreview {
            target: FULL.into(),
            recursive: true,
        },
        common::ok(format!("destroy\t{FULL}\ndestroy\t{NEW}\nreclaim\t0\n").as_bytes()),
    );
    let (status, page) = apply(&lab, &cookie, &page, FULL).await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert_eq!(reason(&page), "stale");
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn single_snapshot_destroy_checks_the_dry_run_and_does_not_claim_unverified_success() {
    let lab = leaf();
    let cookie = session(&lab.router).await;
    let body = "action=destroy_snapshot&name=tank/media/photos@before";
    dry(
        &lab,
        FIRST,
        false,
        format!("destroy\t{FIRST}\ndestroy\t{LATER}\nreclaim\t0\n"),
    );
    let (status, page) = review(&lab, &cookie, body).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{page}");
    assert!(lab.root.commands().is_empty());

    dry(
        &lab,
        FIRST,
        false,
        format!("destroy\t{FIRST}\nreclaim\t2048\n"),
    );
    let (status, page) = review(&lab, &cookie, body).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Estimated space reclaimed: 2.0 KiB (2048 bytes)"));
    let (status, page) = apply(&lab, &cookie, &page, FIRST).await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert_eq!(reason(&page), "unverified");
    assert_eq!(lab.root.commands(), [["destroy", "--", FIRST]]);
}

#[tokio::test]
async fn preview_names_children_holds_clones_and_grant_roots() {
    let lab = leaf();
    let cookie = session(&lab.router).await;
    let (_, page) = review(&lab, &cookie, "action=destroy_dataset&name=tank/media").await;
    assert!(page.contains("The grant root tank/media cannot be destroyed or rolled back"));
    let query = state(PHOTOS, false);
    lab.edit(query, |doc| {
        doc["datasets"][LATER]["properties"]["userrefs"] = native("1");
        doc["datasets"][LATER]["properties"]["clones"] = native("tank/media/check");
    });
    let (_, page) = review(&lab, &cookie, ROLLBACK).await;
    assert!(page.contains("1 user hold(s)"));
    assert!(page.contains("dependent clones: tank/media/check"));
    assert!(!page.contains("name=\"plan\""));
    assert!(lab.root.commands().is_empty());

    let lab = start(Helper::Granting(Some(whole_tank())));
    let cookie = session(&lab.router).await;
    let (_, page) = review(&lab, &cookie, "action=destroy_dataset&name=tank/media").await;
    assert!(page.contains("Child datasets prevent destruction: tank/media/photos"));
}

#[tokio::test]
async fn rollback_uses_plain_rollback_for_the_latest_snapshot() {
    let lab = leaf();
    let cookie = session(&lab.router).await;
    let (status, page) = review(
        &lab,
        &cookie,
        "action=rollback&name=tank/media/photos@later",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("rollback -- tank/media/photos@later"));
    assert!(page.contains("Data written after the selected snapshot will be lost"));
    let (status, page) = apply(&lab, &cookie, &page, LATER).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(lab.root.commands(), [["rollback", "--", LATER]]);
}

const ORIGIN: &str = "tank/media@base";

/// Make the leaf a clone of `ORIGIN`, whose snapshot record says `clones` and `deferred`.
fn cloned(lab: &Lab, clones: &str, deferred: &str) {
    lab.edit(Query::Origin(PHOTOS.into()), |doc| {
        doc["datasets"][PHOTOS]["properties"]["origin"] = native(ORIGIN);
    });
    observation(lab, state(ORIGIN, false), rows(&[ORIGIN]));
    lab.edit(state(ORIGIN, false), |doc| {
        let props = &mut doc["datasets"][ORIGIN]["properties"];
        props["clones"] = native(clones);
        props["defer_destroy"] = native(deferred);
    });
}

#[tokio::test]
async fn a_clone_is_destroyed_only_while_its_origin_certainly_stays() {
    for (clones, deferred, planned) in [
        (PHOTOS, "off", true),
        ("tank/media/other,tank/media/photos", "off", true),
        // Destroying the last clone would also remove the origin.
        (PHOTOS, "on", false),
        // The origin does not know this clone, so its state is uncertain.
        ("tank/media/other", "off", false),
        ("-", "off", false),
    ] {
        let lab = leaf();
        cloned(&lab, clones, deferred);
        let cookie = session(&lab.router).await;
        let (status, page) = review(&lab, &cookie, LEAF).await;
        let label = format!("{clones} {deferred}");
        assert_eq!(status.is_success(), planned, "{label}: {page}");
        assert_eq!(page.contains(r#"name="plan""#), planned, "{label}");
        assert_eq!(page.contains("is deferred for deletion"), !planned);
    }
}

#[tokio::test]
async fn a_recursive_destroy_leaves_other_snapshots_of_the_tree_alone() {
    const FULL: &str = "tank/media@daily";
    const CHILD: &str = "tank/media/photos@daily";
    let lab = leaf();
    let cookie = session(&lab.router).await;
    let tree = state("tank/media", true);
    let all = ["tank/media@other", FULL, CHILD, LATER];
    observation(&lab, tree.clone(), rows(&all));
    let doomed = format!("destroy\t{FULL}\ndestroy\t{CHILD}\nreclaim\t0\n");
    dry(&lab, FULL, true, doomed);
    let body = "action=destroy_snapshot&name=tank/media@daily&recursive=on";
    let (status, page) = review(&lab, &cookie, body).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let heading = "<h1>Review: destroy tank/media@daily and matching descendant snapshots</h1>";
    assert!(page.contains(heading), "{page}");
    for kept in ["tank/media@other", LATER] {
        assert!(!page.contains(&format!("Remove snapshot: {kept}")));
    }
    lab.root.after(tree, rows(&["tank/media@other", LATER]));
    let (status, page) = apply(&lab, &cookie, &page, FULL).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(lab.root.commands(), [["destroy", "-r", "--", FULL]]);
}

#[tokio::test]
async fn a_rollback_is_done_only_when_the_selected_snapshot_is_the_latest() {
    const NEWER: &str = "tank/media/photos@newer";
    type After = fn(&Lab);
    let cases: [(&str, After, Option<&str>); 4] = [
        ("only the selected snapshot is left", |_| (), None),
        (
            "a newer snapshot appeared",
            |lab| lab.root.after(state(PHOTOS, false), rows(&[FIRST, NEWER])),
            Some("unverified"),
        ),
        (
            "another snapshot has the name",
            |lab| {
                let Run::Success { stdout, stderr } = rows(&[FIRST]) else {
                    unreachable!()
                };
                let text = String::from_utf8(stdout).unwrap();
                let stdout = text.replace("\"1000\"", "\"7\"").into_bytes();
                let replaced = Run::Success { stdout, stderr };
                lab.root.after(state(PHOTOS, false), replaced);
            },
            Some("unverified"),
        ),
        (
            "another dataset has the name",
            |lab| {
                let fake = Fake::inventory(&["idle"]);
                fake.edit(Query::DatasetList, |doc| {
                    doc["datasets"][PHOTOS]["properties"]["guid"]["value"] = json!("7");
                });
                lab.root
                    .after(Query::DatasetList, fake.reading(&Query::DatasetList));
            },
            Some("unverified"),
        ),
    ];
    for (case, after, code) in cases {
        let lab = leaf();
        let cookie = session(&lab.router).await;
        let (_, page) = review(&lab, &cookie, ROLLBACK).await;
        lab.root.after(state(PHOTOS, false), rows(&[FIRST]));
        after(&lab);
        let (status, page) = apply(&lab, &cookie, &page, FIRST).await;
        match code {
            None => assert_eq!(status, StatusCode::OK, "{case}: {page}"),
            Some(code) => assert_eq!(reason(&page), code, "{case}"),
        }
        assert_eq!(lab.root.commands(), [["rollback", "-r", "--", FIRST]]);
    }
}

#[tokio::test]
async fn a_forged_plan_cannot_destroy_another_dataset_than_it_names() {
    use zino_core::change::{Destructive, DestructiveAction, Target};
    use zino_core::reason::Reason;
    use zino_helper::{self as helper, DatasetOp, DatasetRequest};
    let lab = leaf();
    for action in [
        DestructiveAction::Dataset("tank/volume".into()),
        DestructiveAction::Rollback("tank/volume@daily".into()),
        DestructiveAction::Dataset(FIRST.into()),
    ] {
        let forged = Destructive {
            action,
            dataset: Target {
                name: PHOTOS.into(),
                guid: "1".into(),
            },
            snapshots: Vec::new(),
            rollback_to: None,
            reclaim: None,
        };
        let request = DatasetRequest::new(media(), DatasetOp::Destructive(forged));
        let body = serde_json::to_vec(&request).unwrap();
        let grants = granted(Some(&media()));
        let response = helper::handle(lab.root.as_ref(), false, &grants, &body).await;
        assert_eq!(response.reason, Some(Reason::BadRequest));
    }
    assert!(lab.root.commands().is_empty());
}
