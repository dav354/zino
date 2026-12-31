use crate::common::helper::{
    ENCRYPTED as ROOT, Step, key_member, key_query, key_reading, key_request, set_passphrase,
};

use super::*;

const FIXTURE_PASSPHRASE: &str = "fixture-not-a-real-key";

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
        assert!(page.contains("After every restart of the host the filesystem stays locked"));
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
        doc["pools"]["tank"]["properties"]["feature@encryption"]["value"] = json!("disabled")
    });
    let (status, page) = lab.post("/changes/create", Some(&cookie), form).await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert!(page.contains("feature@encryption is not enabled"));
}

#[tokio::test]
async fn helper_refuses_changed_key_location_and_checks_loaded_key() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let mut reading = key_reading(&lab.root, "prompt", "off");
    set_keys(&lab, &reading);
    let (status, review) = load_preview(&lab, &cookie).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert!(review.contains("key loaded, no mount, because canmount is off"));
    assert!(review.contains("Review: load key on tank/media/photos"));
    assert!(review.contains(r#"autocomplete="current-password""#));
    assert!(!review.contains("minlength"));
    let body = format!("plan={}&passphrase={FIXTURE_PASSPHRASE}", plan_id(&review));
    lab.root.edit(key_query(), |doc| {
        set_source(doc, ROOT, "keylocation", "file:///root/key", "LOCAL", "-")
    });
    let (status, page) = lab.post("/changes/apply", Some(&cookie), &body).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&page), "stale");
    assert!(!page.contains(FIXTURE_PASSPHRASE));
    assert!(lab.root.commands().is_empty());
    set_keys(&lab, &reading);
    let (_, review) = load_preview(&lab, &cookie).await;
    set_source(&mut reading, ROOT, "keystatus", "available", "NONE", "-");
    lab.root.after(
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
    let mut reading = key_reading(&lab.root, "prompt", "on");
    set_keys(&lab, &reading);
    let (status, review) = load_preview(&lab, &cookie).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert!(review.contains("key loaded, mounted at /mnt/media/photos"));
    set_source(&mut reading, ROOT, "keystatus", "available", "NONE", "-");
    set_source(&mut reading, "tank/media", "guid", "424242", "NONE", "-");
    lab.root.after(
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
    assert_eq!(reason(&result), "key_partly_applied");
    assert_eq!(lab.root.commands(), [["load-key", "--", ROOT]]);
}

#[tokio::test]
async fn key_changes_refuse_members_outside_the_grant_and_path_overrides() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let mut reading = key_reading(&lab.root, "file:///root/key", "on");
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
    let mut request = key_request(&reading, "load");
    // As if nobody had seen the clone.
    request["op"]["key"]["plan"]["members"] = json!([]);
    let answer = zino_helper::handle(
        &*lab.root,
        false,
        &granted(Some(&media())),
        &serde_json::to_vec(&request).unwrap(),
    )
    .await;
    assert_eq!(answer.reason, Some(zino_core::reason::Reason::Stale));
    set_passphrase(&mut request, FIXTURE_PASSPHRASE);
    let answer = zino_helper::handle(
        &*lab.root,
        false,
        &granted(Some(&media())),
        &serde_json::to_vec(&request).unwrap(),
    )
    .await;
    assert_eq!(answer.reason, Some(zino_core::reason::Reason::BadRequest));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_key_stored_in_a_file_is_never_changed_to_a_prompt() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let mut reading = key_reading(&lab.root, "file:///root/key", "on");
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
    let mut request = key_request(&reading, "change");
    set_passphrase(&mut request, FIXTURE_PASSPHRASE);
    let answer = zino_helper::handle(
        &*lab.root,
        false,
        &granted(Some(&media())),
        &serde_json::to_vec(&request).unwrap(),
    )
    .await;
    assert_eq!(answer.reason, Some(zino_core::reason::Reason::BadRequest));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn a_key_review_shows_every_command_and_its_effect() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    for (canmount, shared, commands, effect) in [
        (
            "off",
            "off",
            "load-key -- NAME",
            "key loaded, no mount, because canmount is off",
        ),
        (
            "on",
            "off",
            "load-key -- NAME\nmount -- NAME",
            "key loaded, mounted at /mnt/media/photos",
        ),
        (
            "on",
            "on",
            "load-key -- NAME\nmount -- NAME\nshare -- NAME",
            "key loaded, mounted at /mnt/media/photos and shared",
        ),
    ] {
        let mut reading = key_reading(&lab.root, "prompt", canmount);
        reading["datasets"][ROOT]["properties"]["sharenfs"]["value"] = json!(shared);
        set_keys(&lab, &reading);
        let (_, review) = load_preview(&lab, &cookie).await;
        let shown = review.split("<pre data-command>").nth(1).unwrap();
        let shown = shown.split("</pre>").next().unwrap();
        let commands = commands.replace("NAME", ROOT);
        assert_eq!(shown.trim().replace("/usr/sbin/zfs ", ""), commands);
        assert!(review.contains(effect), "{review}");
    }
}

#[tokio::test]
async fn a_load_mounts_what_uses_the_key_and_the_page_says_what_is_left() {
    let lab = start(Helper::Granting(Some(media())));
    let cookie = session(&lab.router).await;
    let mut reading = key_reading(&lab.root, "prompt", "on");
    let (inner, off) = ("tank/media/photos/2026", "tank/media/photos/off");
    key_member(
        &mut reading,
        inner,
        "9002",
        ["/tank/photos/2026", "on", "off"],
    );
    key_member(&mut reading, off, "9004", ["/tank/off", "noauto", "off"]);
    set_keys(&lab, &reading);
    let (_, review) = load_preview(&lab, &cookie).await;
    let shown = review.split("<pre data-command>").nth(1).unwrap();
    let shown = shown.split("</pre>").next().unwrap();
    let commands = format!("load-key -- {ROOT}\nmount -- {ROOT}\nmount -- {inner}");
    assert_eq!(shown.trim().replace("/usr/sbin/zfs ", ""), commands);
    for line in [
        format!("{inner}: mounted at /tank/photos/2026"),
        format!("{off}: stays unmounted, because canmount is noauto"),
    ] {
        assert!(review.contains(&line), "{line}: {review}");
    }
    let all = [ROOT, inner, off];
    let steps = [
        (&all[..], "keystatus", "available", true),
        (&[ROOT], "mounted", "yes", true),
        (&[], "mounted", "yes", false),
    ];
    for (names, property, value, ok) in steps {
        for name in names {
            set_source(&mut reading, name, property, value, "NONE", "-");
        }
        let now = common::ok(&serde_json::to_vec(&reading).unwrap());
        lab.root.steps.lock().unwrap().push_back(Step {
            ok,
            readings: vec![(key_query(), now)],
            meanwhile: None,
        });
    }
    let form = format!("plan={}&passphrase={FIXTURE_PASSPHRASE}", plan_id(&review));
    let (status, page) = lab.post("/changes/apply", Some(&cookie), &form).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&page), "key_partly_applied");
    assert!(
        page.contains("<code>zfs mount NAME</code> as root"),
        "{page}"
    );
    assert!(page.contains(&format!("<li>{inner}</li>")), "{page}");
    assert!(!page.contains(&format!("<li>{ROOT}</li>")) && !page.contains(off));
}
