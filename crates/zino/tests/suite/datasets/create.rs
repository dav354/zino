use super::*;

#[tokio::test]
async fn media_choices_are_removable_and_follow_the_reviewed_parent() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let (status, _) = text(
        &lab.router,
        "/changes/create?dataset=tank/media",
        Some(&cookie),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = "dataset=tank/media&name=films&preset=media&atime=off&recordsize=1048576";
    let (status, page) = lab.post("/changes/create", Some(&cookie), body).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let calls = lab.recorder.calls();
    assert!(!calls.contains(&Query::Settable));
    assert_eq!(
        calls
            .iter()
            .filter(|q| **q == Query::SettableOf("tank/media".into()))
            .count(),
        2
    );
    for effect in [
        "Preset: Media v1",
        "recordsize=1M (1048576 bytes) (Local)",
        "atime=off (Local)",
        "compression=lz4 (Inherited from tank)",
    ] {
        assert!(page.contains(effect), "{effect}");
    }
    assert!(
        page.contains(
            "/usr/sbin/zfs create -o atime=off -o recordsize=1048576 -- tank/media/films"
        )
    );
    let (_, cleared) = lab
        .post(
            "/changes/create",
            Some(&cookie),
            "dataset=tank/media&name=films&preset=media&atime=&recordsize=",
        )
        .await;
    assert!(cleared.contains("/usr/sbin/zfs create -- tank/media/films"));
    assert!(cleared.contains("atime=on (Default)"));
    let change = |doc: &mut serde_json::Value| {
        set_source(doc, "tank/media", "compression", "lz4", "LOCAL", "-")
    };
    // First only the helper sees a new source, then serve sees it too.
    lab.root.edit(Query::Settable, change);
    for (preview, noticed_by) in [(page, "stale"), (cleared, "changed")] {
        let (status, result) = lab
            .post(
                "/changes/apply",
                Some(&cookie),
                &format!("plan={}", plan_id(&preview)),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{result}");
        assert_eq!(reason(&result), noticed_by);
        lab.recorder.edit(Query::Settable, change);
    }
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn invalid_creations_get_no_plan() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    lab.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["feature@large_blocks"]["value"] = json!("disabled");
    });
    for (body, reason) in [
        (
            "dataset=tank/media&name=photos&preset=general",
            "Already exists",
        ),
        (
            "dataset=tank/media&name=-o&preset=general",
            "letters, digits, spaces and",
        ),
        (
            "dataset=tank/media&name=a/b&preset=general",
            "letters, digits, spaces and",
        ),
        (
            "dataset=tank&name=sibling&preset=general",
            "only in tank/media",
        ),
        (
            "dataset=tank/volume&name=a&preset=general",
            "volume cannot have children",
        ),
        (
            "dataset=tank/locked&name=a&preset=general",
            "parent is locked",
        ),
        (
            "dataset=tank/media&name=a&preset=vm&size=1000",
            "multiple of the block size",
        ),
        (
            "dataset=tank/media&name=a&preset=vm&size=16384&atime=on",
            "atime: a volume does not have this property",
        ),
        (
            "dataset=tank/media&name=a&preset=media&recordsize=1048576",
            "never enables features",
        ),
    ] {
        let (status, page) = lab.post("/changes/create", Some(&cookie), body).await;
        assert_ne!(status, StatusCode::OK, "{body}");
        assert!(page.contains(reason), "{body}: {page}");
        assert!(!page.contains(r#"name="plan""#));
    }
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn volume_creation_checks_the_reported_block_size_and_guid() {
    for (block, guid, expected) in [
        ("16384", "4242", StatusCode::OK),
        ("8192", "4242", StatusCode::CONFLICT),
        ("16384", "42", StatusCode::CONFLICT),
    ] {
        let lab = start(Helper::Granting(Some(media())));
        let cookie = session(&lab.router).await;
        let name = "tank/media/vm-disk";
        let (_, page) = lab
            .post(
                "/changes/create",
                Some(&cookie),
                "dataset=tank/media&name=vm-disk&preset=vm&size=33554432&volblocksize=16384",
            )
            .await;
        assert!(page.contains("Preset: VM volume v1"));
        assert!(page.contains("/usr/sbin/zfs create -V 33554432 -b 16384 -- tank/media/vm-disk"));
        let after = Fake::inventory(&["idle"]);
        for query in [Query::DatasetList, Query::Settable] {
            after.edit(query.clone(), |doc| {
                let mut record = doc["datasets"]["tank/volume"].clone();
                record["name"] = json!(name);
                record["properties"]["guid"]["value"] = json!("4242");
                doc["datasets"][name] = record;
            });
            let reading = after.reading(&query);
            lab.root.after(query, reading);
        }
        let probe = common::lifecycle_probe("create-props");
        let mut doc: serde_json::Value =
            serde_json::from_str(probe["stdout"].as_str().unwrap()).unwrap();
        let mut record = doc["datasets"]["tank/media/vm"].clone();
        record["name"] = json!(name);
        record["properties"]["guid"] = json!({"value":guid,"source":{"type":"NONE","data":"-"}});
        record["properties"]["volblocksize"]["value"] = json!(block);
        doc["datasets"] = json!({name: record});
        lab.root.set(
            Query::VolumeBlockSize(name.into()),
            common::ok(&serde_json::to_vec(&doc).unwrap()),
        );
        let (status, result) = lab
            .post(
                "/changes/apply",
                Some(&cookie),
                &format!("plan={}", plan_id(&page)),
            )
            .await;
        assert_eq!(status, expected, "{result}");
        assert_eq!(
            lab.root.commands(),
            [["create", "-V", "33554432", "-b", "16384", "--", name]]
        );
    }
}

#[tokio::test]
async fn a_refused_creation_names_the_field() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let volume = "preset=vm&name=disk&size=";
    for (form, why) in [
        ("preset=general&name=a/b", "Name: "),
        ("preset=general&name=", "Enter a name."),
        ("preset=general&name=a&recordsize=100K", "Nearest to 100K"),
        ("preset=general&name=a&quota=none", "quota: leave it empty"),
        (
            "preset=general&name=a&quota=lots",
            "supported value for quota",
        ),
        (&format!("{volume}many"), "Volume size: use whole bytes"),
        (
            &format!("{volume}10G&volblocksize=x"),
            "volblocksize: use a size",
        ),
        (
            &format!("{volume}10G&volblocksize=1M"),
            "volblocksize must be",
        ),
        (&format!("{volume}1000"), "multiple of the block size, 16K."),
    ] {
        let form = format!("dataset=tank/media&{form}");
        let (status, page) = lab.post("/changes/create", Some(&cookie), &form).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{form}: {page}");
        assert!(page.contains(why), "{form}: {page}");
    }
}
