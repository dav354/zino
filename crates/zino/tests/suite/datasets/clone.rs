use super::*;

const SNAPSHOT: &str = "tank/media@daily";
const DEST: &str = "tank/media/check";
const BODY: &str = "snapshot=tank/media@daily&target=tank/media/check";

fn with_snapshot() -> Lab {
    let lab = start(Helper::Granting(Some(media())));
    let query = Query::Snapshots("tank/media".into());
    let snapshot = listing(&[SNAPSHOT]);
    lab.recorder.replace(query.clone(), snapshot.clone());
    lab.root.set(query, snapshot);
    lab
}

fn after(lab: &Lab, origin: &str, edit: impl FnOnce(&mut serde_json::Value)) {
    after_at(lab, DEST, origin, edit);
}

fn after_at(lab: &Lab, target: &str, origin: &str, edit: impl FnOnce(&mut serde_json::Value)) {
    let listed = Fake::inventory(&["idle"]);
    listed.edit(Query::DatasetList, |doc| {
        let mut row = doc["datasets"]["tank/media/photos"].clone();
        row["name"] = json!(target);
        row["properties"]["guid"]["value"] = json!("4242");
        doc["datasets"][target] = row;
        edit(doc);
    });
    let capture = common::lifecycle_probe("clones-root");
    let mut doc: serde_json::Value =
        serde_json::from_str(capture["stdout"].as_str().unwrap()).unwrap();
    let mut row = doc["datasets"][DEST].clone();
    row["properties"]["guid"] = json!({"value":"4242", "source":{"type":"NONE","data":"-"}});
    row["name"] = json!(target);
    row["properties"]["origin"]["value"] = json!(origin);
    doc["datasets"] = json!({target: row});
    lab.root.after_all([
        (Query::DatasetList, listed.reading(&Query::DatasetList)),
        (
            Query::Origin(target.into()),
            common::ok(&serde_json::to_vec(&doc).unwrap()),
        ),
    ]);
}

#[tokio::test]
async fn clone_runs_one_command_and_verifies_the_origin() {
    for (origin, expected) in [
        (SNAPSHOT, StatusCode::OK),
        ("tank/media@other", StatusCode::CONFLICT),
    ] {
        let lab = with_snapshot();
        let cookie = session(&lab.router).await;
        let (_, dataset) = text(&lab.router, "/snapshots/tank/media@daily", Some(&cookie)).await;
        assert!(dataset.contains(r#"data-form="clone""#));
        let (status, page) = lab.post("/changes/clone", Some(&cookie), BODY).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains("/usr/sbin/zfs clone -- tank/media@daily tank/media/check"));
        assert!(page.contains("Origin: tank/media@daily"));
        assert!(page.contains("cloning activates it"));
        assert!(!page.contains(r#"name="confirm""#));
        after(&lab, origin, |_| ());
        let (status, page) = lab
            .post(
                "/changes/apply",
                Some(&cookie),
                &format!("plan={}", plan_id(&page)),
            )
            .await;
        assert_eq!(status, expected, "{page}");
        assert_eq!(lab.root.commands(), [["clone", "--", SNAPSHOT, DEST]]);
        assert_eq!(page.contains("Done: clone"), status.is_success());
    }
}

#[tokio::test]
async fn a_clone_whose_surroundings_changed_meanwhile_is_unverified() {
    type Change = fn(&mut serde_json::Value);
    let cases: [(&str, Change); 4] = [
        ("the source was replaced", |doc| {
            doc["datasets"]["tank/media"]["properties"]["guid"]["value"] = json!("7");
        }),
        ("the clone is missing", |doc| {
            doc["datasets"].as_object_mut().unwrap().remove(DEST);
        }),
        ("the clone is another type", |doc| {
            let mut volume = doc["datasets"]["tank/volume"].clone();
            volume["name"] = json!(DEST);
            volume["properties"]["guid"]["value"] = json!("4242");
            doc["datasets"][DEST] = volume;
        }),
        ("the snapshot was replaced", |_| ()),
    ];
    for (case, change) in cases {
        let lab = with_snapshot();
        let cookie = session(&lab.router).await;
        let (_, page) = lab.post("/changes/clone", Some(&cookie), BODY).await;
        after(&lab, SNAPSHOT, change);
        if case == "the snapshot was replaced" {
            let query = Query::Snapshots("tank/media".into());
            let Run::Success { stdout, stderr } = listing(&[SNAPSHOT]) else {
                unreachable!()
            };
            let stdout = String::from_utf8(stdout)
                .unwrap()
                .replace("\"1000\"", "\"1001\"");
            let stdout = stdout.into_bytes();
            lab.root.after(query, Run::Success { stdout, stderr });
        }
        let submit = format!("plan={}", plan_id(&page));
        let (_, page) = lab.post("/changes/apply", Some(&cookie), &submit).await;
        assert_eq!(reason(&page), "unverified", "{case}");
    }
}

#[tokio::test]
async fn a_clone_below_another_parent_checks_that_parent_too() {
    const BELOW: &str = "tank/media/photos/check";
    for (replaced, code) in [(false, None), (true, Some("unverified"))] {
        let lab = with_snapshot();
        let cookie = session(&lab.router).await;
        let body = format!("snapshot={SNAPSHOT}&target={BELOW}");
        let (_, page) = lab.post("/changes/clone", Some(&cookie), &body).await;
        after_at(&lab, BELOW, SNAPSHOT, |doc| {
            if replaced {
                doc["datasets"]["tank/media/photos"]["properties"]["guid"]["value"] = json!("7");
            }
        });
        let submit = format!("plan={}", plan_id(&page));
        let (status, page) = lab.post("/changes/apply", Some(&cookie), &submit).await;
        match code {
            Some(code) => assert_eq!(reason(&page), code),
            None => assert_eq!(status, StatusCode::OK, "{page}"),
        }
    }
}

#[tokio::test]
async fn a_forged_clone_plan_cannot_name_another_source_or_parent() {
    use zino_core::change::{CloneSnapshot, Target};
    use zino_core::reason::Reason;
    use zino_helper::{self as helper, DatasetOp, DatasetRequest};
    let lab = with_snapshot();
    let own = |name: &str| Target {
        name: name.into(),
        guid: media().guid,
    };
    for (source, parent) in [
        ("tank/media/photos", "tank/media"),
        ("tank/media", "tank/media/photos"),
    ] {
        let forged = CloneSnapshot {
            source: own(source),
            snapshot: Target {
                name: SNAPSHOT.into(),
                guid: "1000".into(),
            },
            parent: own(parent),
            name: DEST.into(),
        };
        let request = DatasetRequest::new(media(), DatasetOp::Clone(forged));
        let body = serde_json::to_vec(&request).unwrap();
        let grants = granted(Some(&media()));
        let response = helper::handle(lab.root.as_ref(), false, &grants, &body).await;
        assert_eq!(response.reason, Some(Reason::BadRequest));
    }
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn invalid_targets_and_changed_snapshot_guids_are_refused() {
    let lab = with_snapshot();
    let cookie = session(&lab.router).await;
    for (target, message) in [
        ("tank/outside", "must be inside tank/media"),
        ("tank/media/photos", "already exists"),
        ("tank/volume/check", "A volume cannot have children"),
        ("tank/media/-o", "valid target"),
    ] {
        let (status, page) = lab
            .post(
                "/changes/clone",
                Some(&cookie),
                &format!("snapshot={SNAPSHOT}&target={target}"),
            )
            .await;
        assert!(!status.is_success(), "{page}");
        assert!(page.contains(message), "{page}");
    }
    let (_, page) = lab.post("/changes/clone", Some(&cookie), BODY).await;
    // Leave serve's reading unchanged so the helper has to refuse independently.
    lab.root.edit(Query::Snapshots("tank/media".into()), |doc| {
        doc["datasets"][SNAPSHOT]["properties"]["guid"]["value"] = json!("8888");
    });
    let (status, page) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}", plan_id(&page)),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert_eq!(reason(&page), "stale");
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn helper_requires_the_destination_to_be_inside_the_same_grant() {
    use zino_core::change::{CloneSnapshot, Target};
    use zino_core::reason::Reason;
    use zino_helper::{self as helper, DatasetOp, DatasetRequest};

    let lab = with_snapshot();
    let grant = media();
    let input = DatasetRequest::new(
        grant.clone(),
        DatasetOp::Clone(CloneSnapshot {
            source: Target {
                name: grant.name.clone(),
                guid: grant.guid.clone(),
            },
            snapshot: Target {
                name: SNAPSHOT.into(),
                guid: "1000".into(),
            },
            parent: Target {
                name: "tank".into(),
                guid: whole_tank().guid,
            },
            name: "tank/outside".into(),
        }),
    );
    let response = helper::handle(
        lab.root.as_ref(),
        false,
        &granted(Some(&grant)),
        &serde_json::to_vec(&input).unwrap(),
    )
    .await;
    assert_eq!(response.reason, Some(Reason::NotGranted));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn the_helper_says_why_a_reviewed_clone_no_longer_fits() {
    type Later = fn(&Lab);
    let cases: [(&str, Later); 2] = [
        ("exists", |lab| {
            lab.root.edit(Query::DatasetList, |doc| {
                let mut row = doc["datasets"]["tank/media/photos"].clone();
                row["name"] = json!(DEST);
                row["properties"]["guid"]["value"] = json!("4242");
                doc["datasets"][DEST] = row;
            });
        }),
        ("status_failed", |lab| {
            let denied = Run::Error(zino_core::zpool::ReadError::Denied);
            lab.root.set(Query::Snapshots("tank/media".into()), denied);
        }),
    ];
    for (code, later) in cases {
        let lab = with_snapshot();
        let cookie = session(&lab.router).await;
        let (_, page) = lab.post("/changes/clone", Some(&cookie), BODY).await;
        // Only the helper sees the change; `serve` still has the reviewed state.
        later(&lab);
        let submit = format!("plan={}", plan_id(&page));
        let (_, page) = lab.post("/changes/apply", Some(&cookie), &submit).await;
        assert_eq!(reason(&page), code);
        assert!(lab.root.commands().is_empty());
    }
}
