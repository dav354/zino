use super::*;

const POOL: &str = "tank";
const ROOT: &str = "tank/media/photos";
const FIXTURE_PASSPHRASE: &str = "fixture-not-a-real-key";

fn key_query() -> Query {
    Query::Keys(POOL.into())
}

fn key_reading(lab: &Lab, location: &str, canmount: &str) -> serde_json::Value {
    let run = lab.root.readings.lock().unwrap()[&Query::DatasetList].clone();
    let Run::Success { stdout, .. } = run else {
        panic!("expected a listing")
    };
    let mut reading: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    reading["output_version"]["command"] = json!("zfs get");
    let records = reading["datasets"].as_object_mut().unwrap();
    records.retain(|_, record| record["pool"] == POOL);
    let property = |value| json!({"value": value, "source": {"type": "NONE", "data": "-"}});
    for (name, record) in records {
        let volume = record["type"] == "VOLUME";
        let root = name == ROOT;
        let props = record["properties"].as_object_mut().unwrap();
        for (key, value) in [
            ("encryptionroot", if root { ROOT } else { "-" }),
            ("keystatus", if root { "unavailable" } else { "-" }),
            ("keyformat", if root { "passphrase" } else { "none" }),
            ("keylocation", if root { location } else { "none" }),
            ("mounted", if volume { "-" } else { "no" }),
            ("canmount", if volume { "-" } else { canmount }),
            ("sharenfs", if volume { "-" } else { "off" }),
            ("sharesmb", if volume { "-" } else { "off" }),
        ] {
            props.insert(key.into(), property(value));
        }
    }
    reading
}

async fn load_preview(lab: &Lab, cookie: &str) -> (StatusCode, String) {
    lab.post(
        "/changes/key",
        Some(cookie),
        &format!("dataset={ROOT}&action=load"),
    )
    .await
}

fn set_keys(lab: &Lab, reading: &serde_json::Value) {
    let reading = common::ok(&serde_json::to_vec(reading).unwrap());
    lab.recorder.replace(key_query(), reading.clone());
    lab.root.set(key_query(), reading);
}

#[tokio::test]
async fn encrypted_creation_accepts_a_passphrase_only_at_apply() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let form = "dataset=tank/media&name=private&preset=general&encrypted=on";
    let (status, page) = lab
        .post(
            "/changes/create",
            Some(&cookie),
            &format!("{form}&passphrase={FIXTURE_PASSPHRASE}"),
        )
        .await;
    assert_ne!(status, StatusCode::OK);
    assert!(!page.contains(FIXTURE_PASSPHRASE));
    for suffix in [
        "".into(),
        format!("&passphrase={FIXTURE_PASSPHRASE}&repeat_passphrase=different"),
        "&passphrase=too-short%0A&repeat_passphrase=too-short%0A".into(),
    ] {
        let (status, page) = lab.post("/changes/create", Some(&cookie), form).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains(r#"name="repeat_passphrase""#));
        assert!(!page.contains("current-password"));
        let body = format!("plan={}{suffix}", plan_id(&page));
        let (status, page) = lab.post("/changes/apply", Some(&cookie), &body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(!page.contains(FIXTURE_PASSPHRASE));
        assert_eq!(
            lab.post("/changes/apply", Some(&cookie), &body).await.0,
            StatusCode::GONE
        );
    }
    assert!(lab.root.commands().is_empty());
    lab.edit(Query::PoolFeatures, |doc| {
        doc["pools"][POOL]["properties"]["feature@encryption"]["value"] = json!("disabled")
    });
    let (status, page) = lab.post("/changes/create", Some(&cookie), form).await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert!(page.contains("feature@encryption is not enabled"));
}

#[tokio::test]
async fn helper_refuses_changed_key_location_and_checks_loaded_key() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let mut reading = key_reading(&lab, "prompt", "off");
    set_keys(&lab, &reading);
    let (status, review) = load_preview(&lab, &cookie).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert!(review.contains("key loaded (no mount)"));
    assert!(review.contains(r#"autocomplete="current-password""#));
    assert!(!review.contains("minlength"));
    let body = format!("plan={}&passphrase={FIXTURE_PASSPHRASE}", plan_id(&review));
    lab.root.edit(key_query(), |doc| {
        set_source(doc, ROOT, "keylocation", "file:///root/key", "LOCAL", "-")
    });
    let (status, page) = lab.post("/changes/apply", Some(&cookie), &body).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("changed after the preview"));
    assert!(!page.contains(FIXTURE_PASSPHRASE));
    assert!(lab.root.commands().is_empty());
    set_keys(&lab, &reading);
    let (_, review) = load_preview(&lab, &cookie).await;
    set_source(&mut reading, ROOT, "keystatus", "available", "NONE", "-");
    lab.root.after_zfs.lock().unwrap().insert(
        key_query(),
        common::ok(&serde_json::to_vec(&reading).unwrap()),
    );
    let (status, done) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}&passphrase={FIXTURE_PASSPHRASE}", plan_id(&review)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(!done.contains(FIXTURE_PASSPHRASE));
    assert_eq!(lab.root.commands(), [["load-key", "--", ROOT]]);
}

#[tokio::test]
async fn a_replaced_grant_after_loading_does_not_mount_the_root() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let mut reading = key_reading(&lab, "prompt", "on");
    set_keys(&lab, &reading);
    let (status, review) = load_preview(&lab, &cookie).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert!(review.contains("key loaded and filesystem mounted"));
    set_source(&mut reading, ROOT, "keystatus", "available", "NONE", "-");
    set_source(&mut reading, "tank/media", "guid", "424242", "NONE", "-");
    lab.root.after_zfs.lock().unwrap().insert(
        key_query(),
        common::ok(&serde_json::to_vec(&reading).unwrap()),
    );
    let (status, result) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}&passphrase={FIXTURE_PASSPHRASE}", plan_id(&review)),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{result}");
    assert!(result.contains("Only part of the key operation completed"));
    assert_eq!(lab.root.commands(), [["load-key", "--", ROOT]]);
}

#[tokio::test]
async fn key_changes_refuse_members_outside_the_grant_and_path_overrides() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let mut reading = key_reading(&lab, "file:///root/key", "on");
    set_keys(&lab, &reading);
    let (status, review) = load_preview(&lab, &cookie).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert!(!review.contains(r#"name="passphrase""#));
    let (status, result) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}&keylocation=file:///other", plan_id(&review)),
        )
        .await;
    assert_ne!(status, StatusCode::OK);
    assert!(!result.contains("file:///other"));
    let sibling = "tank/external-clone";
    let mut record = reading["datasets"][ROOT].clone();
    record["name"] = json!(sibling);
    record["properties"]["guid"]["value"] = json!("4242");
    reading["datasets"][sibling] = record;
    set_keys(&lab, &reading);
    let (status, page) = load_preview(&lab, &cookie).await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert!(page.contains("outside the helper&#39;s grant"), "{page}");
    assert!(!page.contains(r#"name="plan""#));
    let target = &reading["datasets"][ROOT]["properties"];
    let mut request = json!({
        "version": 2,
        "grant": media(),
        "op": {"key": {"plan": {
            "name": ROOT,
            "action": "load",
            "before": {
                "guid": target["guid"]["value"].as_str().unwrap().parse::<u64>().unwrap(),
                "root": ROOT, "format": "passphrase", "location": "file:///root/key", "status": "unavailable",
                "mount": {"mounted": false, "mountpoint": target["mountpoint"]["value"], "canmount": "on", "shared": false},
            },
            "members": [],
        }}},
    });
    let answer = zfsui::helper::handle(
        &*lab.root,
        false,
        &granted(Some(&media())),
        &serde_json::to_vec(&request).unwrap(),
    )
    .await;
    assert_eq!(answer.reason, Some(zfsui::helper::Reason::Stale));
    request["op"]["key"]["passphrase"] = json!(FIXTURE_PASSPHRASE);
    let answer = zfsui::helper::handle(
        &*lab.root,
        false,
        &granted(Some(&media())),
        &serde_json::to_vec(&request).unwrap(),
    )
    .await;
    assert_eq!(answer.reason, Some(zfsui::helper::Reason::BadRequest));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_key_stored_in_a_file_is_never_changed_to_a_prompt() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let mut reading = key_reading(&lab, "file:///root/key", "on");
    set_source(&mut reading, ROOT, "keystatus", "available", "NONE", "-");
    set_keys(&lab, &reading);
    let (status, page) = lab
        .post(
            "/changes/key",
            Some(&cookie),
            &format!("dataset={ROOT}&action=change"),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert!(page.contains("loads its key from a file"), "{page}");
    assert!(!page.contains(r#"name="plan""#));

    // A request that bypasses the preview with a forged prompt plan is refused too.
    let target = &reading["datasets"][ROOT]["properties"];
    let request = json!({
        "version": 2,
        "grant": media(),
        "op": {"key": {"plan": {
            "name": ROOT,
            "action": "change",
            "before": {
                "guid": target["guid"]["value"].as_str().unwrap().parse::<u64>().unwrap(),
                "root": ROOT, "format": "passphrase", "location": "file:///root/key", "status": "available",
                "mount": {"mounted": false, "mountpoint": target["mountpoint"]["value"], "canmount": "on", "shared": false},
            },
            "members": [],
        }, "passphrase": FIXTURE_PASSPHRASE}},
    });
    let answer = zfsui::helper::handle(
        &*lab.root,
        false,
        &granted(Some(&media())),
        &serde_json::to_vec(&request).unwrap(),
    )
    .await;
    assert_eq!(answer.reason, Some(zfsui::helper::Reason::BadRequest));
    assert!(lab.root.commands().is_empty());
}
