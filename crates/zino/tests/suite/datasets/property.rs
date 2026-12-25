use super::*;

#[tokio::test]
async fn reset_previews_each_override_and_refuses_a_changed_branch() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let body = "dataset=tank/media&property=compression&action=reset";
    let (_, page) = lab.post("/changes/property", Some(&cookie), body).await;
    assert!(page.contains("no local overrides"));
    lab.edit(Query::Settable, |doc| {
        for child in ["a", "b"] {
            let name = format!("tank/media/{child}");
            let mut record = doc["datasets"]["tank/media/photos"].clone();
            record["name"] = json!(name);
            record["properties"]["guid"]["value"] = json!(if child == "a" { "42" } else { "43" });
            doc["datasets"][&name] = record;
            set_source(doc, &name, "compression", "off", "LOCAL", "-");
        }
    });
    let (_, page) = lab.post("/changes/property", Some(&cookie), body).await;
    for child in ["a", "b"] {
        assert!(page.contains(&format!(
            "tank/media/{child}: off (Local) → lz4 (Inherited from tank)"
        )));
    }
    assert!(page.contains("/usr/sbin/zfs inherit -r -- compression tank/media"));
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media/a", "compression", "off", "RECEIVED", "-")
    });
    let (status, _) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}", plan_id(&page)),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_property_preview_shows_inheritance_and_runs_one_set() {
    let lab = start(Helper::Granting(Some(whole_tank())));
    // A local override on photos shields it.
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media/photos", "compression", "off", "LOCAL", "-")
    });
    let cookie = session(&lab.router).await;
    let (status, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            "dataset=tank&property=compression&action=set&value=zstd",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Review: set compression=zstd on tank"));
    assert!(page.contains("<li>tank: lz4 (Local) → zstd (Local)</li>"));
    assert!(page.contains("<li>tank/media: lz4 (Inherited from tank), follows the change</li>"));
    assert!(
        page.contains("<li>tank/media/photos: off (Local), unchanged, keeps its own value</li>")
    );
    assert!(page.contains("<li>tank/volume: lz4 (Inherited from tank), follows the change</li>"));
    assert!(page.contains("existing blocks are not recompressed"));
    assert!(page.contains("activates the enabled pool feature feature@zstd_compress"));
    assert!(page.contains("/usr/sbin/zfs set -- compression=zstd tank"));
    assert!(lab.root.commands().is_empty());
    let fake = Fake::inventory(&["idle"]);
    fake.edit(Query::Settable, |doc| {
        set_source(doc, "tank", "compression", "zstd", "LOCAL", "-");
        set_source(doc, "tank/media/photos", "compression", "off", "LOCAL", "-");
    });
    let after = fake.reading(&Query::Settable);
    lab.root.after(Query::Settable, after);
    let (status, page) = lab
        .post(
            "/changes/apply",
            Some(&cookie),
            &format!("plan={}", plan_id(&page)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Done: set compression=zstd on tank"));
    assert!(page.contains("<li>tank: zstd (Local)</li>"));
    assert_eq!(
        lab.root.commands(),
        [["set", "--", "compression=zstd", "tank"]]
    );
}

#[tokio::test]
async fn inherit_and_limit_previews_say_what_they_return_to() {
    let lab = start(Helper::Granting(Some(media())));
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media", "compression", "zstd", "LOCAL", "-")
    });
    let cookie = session(&lab.router).await;
    let (status, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            "dataset=tank%2Fmedia&property=compression&action=inherit",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("<li>tank/media: zstd (Local) → lz4 (Inherited from tank)</li>"));
    assert!(page.contains("/usr/sbin/zfs inherit -- compression tank/media"));

    let (status, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            "dataset=tank%2Fmedia&property=quota&action=set&value=none",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(
        page.contains("<li>tank/media: 128.0 MiB (134217728 bytes) (Local) → none (Local)</li>")
    );
    assert!(page.contains("A hard limit"));
    assert!(page.contains("reports a local value of 0"));
    assert!(page.contains("<li>tank/media/photos: none (Default), unchanged</li>"));
}

#[tokio::test]
async fn unsupported_property_requests_get_no_plan() {
    let lab = start(Helper::Granting(Some(whole_tank())));
    let cookie = session(&lab.router).await;
    lab.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["feature@large_blocks"]["value"] = json!("disabled");
    });
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank/locked", "atime", "off", "TEMPORARY", "-")
    });
    for (body, expected, text) in [
        (
            "dataset=tank&property=dedup&action=set&value=on",
            StatusCode::BAD_REQUEST,
            "Unknown property",
        ),
        (
            "dataset=tank&property=compression&action=set&value=gzip",
            StatusCode::BAD_REQUEST,
            "not a supported value",
        ),
        (
            "dataset=tank&property=quota&action=inherit",
            StatusCode::BAD_REQUEST,
            "never inherited",
        ),
        (
            "dataset=tank&property=atime&action=unknown",
            StatusCode::BAD_REQUEST,
            "Invalid form",
        ),
        (
            "dataset=tank%2Fvolume&property=atime&action=set&value=off",
            StatusCode::BAD_REQUEST,
            "does not apply",
        ),
        (
            "dataset=tank&property=recordsize&action=set&value=1048576",
            StatusCode::CONFLICT,
            "never enables features",
        ),
        (
            "dataset=tank&property=atime&action=set&value=off",
            StatusCode::CONFLICT,
            "temporary",
        ),
        (
            "dataset=tank&property=compression&action=set&value=lz4",
            StatusCode::CONFLICT,
            "already has this value",
        ),
        (
            "dataset=tank%2Fmedia&property=compression&action=inherit",
            StatusCode::CONFLICT,
            "already has this value",
        ),
    ] {
        let (status, page) = lab.post("/changes/property", Some(&cookie), body).await;
        assert_eq!(status, expected, "{body}: {page}");
        assert!(page.contains(text), "{body}: {page}");
        assert!(!page.contains(r#"name="plan""#), "{body}");
    }
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_descendant_on_the_default_follows_a_new_local_value() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let body = "dataset=tank/media&property=atime&action=set&value=off";
    let (status, page) = lab.post("/changes/property", Some(&cookie), body).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("<li>tank/media/photos: on (Default), follows the change</li>"));
}

#[tokio::test]
async fn every_way_to_disable_sync_carries_the_warning() {
    let lab = start(Helper::Granting(Some(whole_tank())));
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank", "sync", "disabled", "LOCAL", "-");
        set_source(doc, "tank/media", "sync", "always", "LOCAL", "-");
    });
    let cookie = session(&lab.router).await;
    let on = |change: &str| format!("dataset=tank%2Fmedia&{change}");
    for (form, warned) in [
        ("property=sync&action=set&value=disabled", true),
        ("property=sync&action=inherit", true),
        ("property=atime&action=set&value=off&sync=disabled", true),
        ("property=sync&action=set&value=standard", false),
        ("property=atime&action=set&value=off", false),
    ] {
        let (status, page) = lab
            .post("/changes/property", Some(&cookie), &on(form))
            .await;
        assert_eq!(status, StatusCode::OK, "{form}: {page}");
        assert!(page.contains("Review: "), "{form}");
        let shown = page.contains("can lose the last seconds of writes");
        assert_eq!(shown, warned, "{form}");
    }
    let (status, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            &on("property=sync&action=set&value=off"),
        )
        .await;
    assert_ne!(status, StatusCode::OK);
    assert!(page.contains("It takes standard, always or disabled."));
    // The capture is from OpenZFS 2.3.9.
    let (status, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            &on("property=defaultuserquota&action=set&value=1G"),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        page.contains("needs a filesystem and OpenZFS 2.4."),
        "{page}"
    );

    // A value set outside Zino does not block a change of another property.
    lab.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media", "compression", "gzip", "LOCAL", "-")
    });
    let (_, page) = lab
        .post(
            "/changes/property",
            Some(&cookie),
            &on("property=compression&action=set&value=gzip&atime=off"),
        )
        .await;
    assert!(
        page.contains("Review: set atime=off on tank/media"),
        "{page}"
    );
    let (status, page) = lab
        .post(
            "/changes/create",
            Some(&cookie),
            "dataset=tank%2Fmedia&name=scratch&preset=general&sync=disabled",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("can lose the last seconds of writes"));
    assert!(page.contains("zfs create -o sync=disabled -- tank/media/scratch"));
}

#[tokio::test]
async fn record_sizes_follow_the_pool_and_stay_usual_for_a_silent_host() {
    // Without the feature, the present value of 1M stays listed.
    for (state, offered) in [
        ("enabled", [true, true, true, false]),
        ("disabled", [true, false, true, false]),
    ] {
        let lab = start(Helper::Granting(Some(whole_tank())));
        let cookie = session(&lab.router).await;
        lab.edit(Query::PoolFeatures, |doc| {
            doc["pools"]["tank"]["properties"]["feature@large_blocks"]["value"] = json!(state);
        });
        lab.edit(Query::Settable, |doc| {
            set_source(doc, "tank/media", "recordsize", "1048576", "LOCAL", "-")
        });
        let uri = "/changes/property?dataset=tank/media&property=recordsize";
        let (status, page) = text(&lab.router, uri, Some(&cookie)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let sizes = ["131072", "524288", "1048576", "2097152"];
        let found = sizes.map(|size| page.contains(&format!(r#"value="{size}""#)));
        assert_eq!(found, offered, "{state}");
    }
}
