use super::*;
use zfsui::change::PropertyAction;

fn action(value: Option<&str>) -> PropertyAction {
    value.map_or(PropertyAction::Inherit, |v| PropertyAction::Set(v.into()))
}

#[path = "reset.rs"]
mod reset;

pub(super) fn settable_now(
    root: &Fake,
) -> std::collections::BTreeMap<String, zfsui::dataset::Settable> {
    let reading = root.readings.lock().unwrap()[&Query::Settable].clone();
    zfsui::dataset::settable(reading.capture()).unwrap()
}

fn plan(root: &Fake, dataset: &str, setting: Setting, value: Option<&str>) -> PropertyChange {
    PropertyChange::plan(&settable_now(root), dataset, setting, action(value)).unwrap()
}

/// Root's settable reading after the next `zfs` command.
fn after(root: &Fake, edit: impl FnOnce(&mut serde_json::Value)) {
    let Run::Success { stdout, .. } = root.readings.lock().unwrap()[&Query::Settable].clone()
    else {
        panic!()
    };
    let mut doc = serde_json::from_slice(&stdout).unwrap();
    edit(&mut doc);
    root.after_zfs.lock().unwrap().insert(
        Query::Settable,
        common::ok(&serde_json::to_vec(&doc).unwrap()),
    );
}

async fn change(root: &Fake, grant: &Grant, plan: PropertyChange) -> Response {
    let body = serde_json::to_vec(&DatasetRequest::new(
        grant.clone(),
        DatasetOp::Property(plan),
    ))
    .unwrap();
    helper::handle(root, false, &granted(Some(grant)), &body).await
}

#[tokio::test]
async fn overriding_an_inherited_value_runs_one_set_and_verifies_the_local_source() {
    let root = Fake::inventory(&["idle"]);
    let change_plan = plan(&root, "tank/media", Setting::Compression, Some("zstd"));
    // The parent supplies the value; the child inherits through the target.
    let names: Vec<_> = change_plan.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["tank", "tank/media", "tank/media/photos"]);
    after(&root, |doc| {
        set_source(doc, "tank/media", "compression", "zstd", "LOCAL", "-");
        set_source(
            doc,
            "tank/media/photos",
            "compression",
            "zstd",
            "INHERITED",
            "tank/media",
        );
    });
    let response = change(&root, &media(), change_plan).await;
    assert!(response.ok(), "{response:?}");
    assert_eq!(
        root.commands(),
        [["set", "--", "compression=zstd", "tank/media"]]
    );
    let Payload::Rows(rows) = response.payload else {
        panic!("no rows: {response:?}")
    };
    assert_eq!(rows[2].source, Source::Inherited("tank/media".into()));
}

#[tokio::test]
async fn returning_to_inheritance_expects_the_nearest_local_ancestor_or_the_default() {
    // compression: tank/media goes back to the lz4 set on tank.
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media", "compression", "zstd", "LOCAL", "-")
    });
    let inherit = plan(&root, "tank/media", Setting::Compression, None);
    assert_eq!(
        inherit.expected(),
        (Some("lz4".into()), Source::Inherited("tank".into()))
    );
    after(&root, |doc| {
        set_source(doc, "tank/media", "compression", "lz4", "INHERITED", "tank")
    });
    let response = change(&root, &media(), inherit).await;
    assert!(response.ok(), "{response:?}");
    assert_eq!(
        root.commands(),
        [["inherit", "--", "compression", "tank/media"]]
    );

    // atime: no ancestor sets it, so only the default source is certain.
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank", "atime", "off", "LOCAL", "-")
    });
    let inherit = plan(&root, "tank", Setting::Atime, None);
    assert_eq!(inherit.expected(), (None, Source::Default));
    after(&root, |doc| {
        set_source(doc, "tank", "atime", "on", "DEFAULT", "-")
    });
    assert!(change(&root, &whole_tank(), inherit).await.ok());

    // Reported as still local: not verified, and never retried.
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media", "atime", "off", "LOCAL", "-")
    });
    let inherit = plan(&root, "tank/media", Setting::Atime, None);
    after(&root, |_| {});
    let response = change(&root, &media(), inherit).await;
    assert_eq!(response.reason, Some(Reason::Unverified));
    assert_eq!(root.commands().len(), 1);
}

#[tokio::test]
async fn clearing_a_limit_expects_a_local_zero_not_the_default() {
    let root = Fake::inventory(&["idle"]);
    let clear = plan(&root, "tank/media", Setting::Quota, Some("none"));
    after(&root, |doc| {
        set_source(doc, "tank/media", "quota", "0", "LOCAL", "-")
    });
    let response = change(&root, &media(), clear.clone()).await;
    assert!(response.ok(), "{response:?}");
    assert_eq!(root.commands(), [["set", "--", "quota=none", "tank/media"]]);

    let root = Fake::inventory(&["idle"]);
    after(&root, |doc| {
        set_source(doc, "tank/media", "quota", "0", "DEFAULT", "-")
    });
    assert_eq!(
        change(&root, &media(), clear).await.reason,
        Some(Reason::Unverified)
    );
    // A reservation on a volume is allowed; quota there is not offered.
    let root = Fake::inventory(&["idle"]);
    let reserve = plan(&root, "tank/volume", Setting::Reservation, Some("8388608"));
    after(&root, |doc| {
        set_source(doc, "tank/volume", "reservation", "8388608", "LOCAL", "-")
    });
    assert!(change(&root, &whole_tank(), reserve).await.ok());
    assert_eq!(
        root.commands(),
        [["set", "--", "reservation=8388608", "tank/volume"]]
    );
}

#[tokio::test]
async fn unsupported_targets_values_and_inheritance_are_never_planned() {
    let root = Fake::inventory(&["idle"]);
    let settable = settable_now(&root);
    for (dataset, setting, value) in [
        ("tank/volume", Setting::Atime, Some("off")),
        ("tank/volume", Setting::Recordsize, Some("4096")),
        ("tank/volume", Setting::Quota, Some("16777216")),
        ("tank/media", Setting::Quota, None),
        ("tank/media", Setting::Reservation, None),
        ("tank/media", Setting::Compression, Some("gzip")),
        ("tank/media", Setting::Recordsize, Some("12345")),
        ("tank/media", Setting::Quota, Some("0")),
        ("tank/missing", Setting::Atime, Some("off")),
        ("-o", Setting::Atime, Some("off")),
    ] {
        assert!(
            PropertyChange::plan(&settable, dataset, setting, action(value)).is_none(),
            "{dataset} {setting:?} {value:?}"
        );
    }
}

#[tokio::test]
async fn property_plans_that_are_stale_ambiguous_or_unsupported_run_nothing() {
    let fresh = || Fake::inventory(&["idle"]);
    let zstd = |root: &Fake| plan(root, "tank/media", Setting::Compression, Some("zstd"));

    // The ancestor's value changed after review.
    let root = fresh();
    let reviewed = zstd(&root);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank", "compression", "zstd", "LOCAL", "-")
    });
    assert_eq!(
        change(&root, &media(), reviewed).await.reason,
        Some(Reason::Stale)
    );
    // Only a descendant's source changed; the value is the same.
    let root = fresh();
    let reviewed = zstd(&root);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media/photos", "compression", "lz4", "LOCAL", "-")
    });
    assert_eq!(
        change(&root, &media(), reviewed).await.reason,
        Some(Reason::Stale)
    );
    // A forged row for a property the volume does not have.
    let root = fresh();
    let mut forged = plan(&root, "tank/volume", Setting::Compression, Some("zstd"));
    forged.setting = Setting::Atime;
    forged.action = PropertyAction::Set("off".into());
    assert_eq!(
        change(&root, &whole_tank(), forged).await.reason,
        Some(Reason::Stale)
    );
    // A received value somewhere in the chain.
    let root = fresh();
    root.edit(Query::Settable, |doc| {
        set_source(
            doc,
            "tank/media/photos",
            "compression",
            "lz4",
            "RECEIVED",
            "-",
        )
    });
    assert_eq!(
        change(&root, &media(), zstd(&root)).await.reason,
        Some(Reason::Unsupported)
    );
    // Nothing to change.
    let root = fresh();
    let same = plan(&root, "tank/media", Setting::Quota, Some("134217728"));
    assert_eq!(
        change(&root, &media(), same).await.reason,
        Some(Reason::NotAllowed)
    );
    let inherited = plan(&root, "tank/media", Setting::Compression, None);
    assert_eq!(
        change(&root, &media(), inherited).await.reason,
        Some(Reason::NotAllowed)
    );
    // Features are never enabled for a plan.
    let root = fresh();
    root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["feature@zstd_compress"]["value"] = json!("disabled");
    });
    assert_eq!(
        change(&root, &media(), zstd(&root)).await.reason,
        Some(Reason::Unsupported)
    );
    let root = fresh();
    root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["feature@large_blocks"]["value"] = json!("disabled");
    });
    let large = plan(&root, "tank/media", Setting::Recordsize, Some("1048576"));
    assert_eq!(
        change(&root, &media(), large).await.reason,
        Some(Reason::Unsupported)
    );
    for limit in [None, Some(524_288)] {
        let mut root = fresh();
        root.max_recordsize = limit;
        let large = plan(&root, "tank/media", Setting::Recordsize, Some("1048576"));
        assert_eq!(
            change(&root, &media(), large).await.reason,
            Some(Reason::Unsupported)
        );
    }
    let root = fresh();
    root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"]["readonly"]["value"] = json!("on");
    });
    assert_eq!(
        change(&root, &media(), zstd(&root)).await.reason,
        Some(Reason::Unsupported)
    );
    // Outside the grant, under another grant, or malformed.
    let root = fresh();
    let parent = plan(&root, "tank", Setting::Atime, Some("off"));
    assert_eq!(
        change(&root, &media(), parent).await.reason,
        Some(Reason::NotGranted)
    );
    let body = serde_json::to_vec(&DatasetRequest::new(
        whole_tank(),
        DatasetOp::Property(zstd(&root)),
    ))
    .unwrap();
    let other = helper::handle(&root, false, &granted(Some(&media())), &body).await;
    assert_eq!(other.reason, Some(Reason::NotGranted));
    let mut bad = zstd(&root);
    bad.action = PropertyAction::Set("gzip-9".into());
    assert_eq!(
        change(&root, &media(), bad).await.reason,
        Some(Reason::BadRequest)
    );
    let mut flag = zstd(&root);
    flag.dataset = "-r".into();
    assert_eq!(
        change(&root, &media(), flag).await.reason,
        Some(Reason::BadRequest)
    );
    root.set(Query::Settable, Run::Error(ReadError::Denied));
    assert_eq!(
        change(&root, &media(), zstd(&fresh())).await.reason,
        Some(Reason::StatusFailed)
    );
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_native_refusal_reports_the_rows_without_success() {
    let mut root = Fake::inventory(&["idle"]);
    root.command = Run::Error(ReadError::CommandFailed);
    let reserve = plan(
        &root,
        "tank/media",
        Setting::Reservation,
        Some("2147483648"),
    );
    let response = change(&root, &media(), reserve).await;
    assert_eq!(response.reason, Some(Reason::CommandFailed));
    let Payload::Rows(rows) = response.payload else {
        panic!("no rows")
    };
    assert_eq!(rows[1].value, "0");
    assert_eq!(root.commands().len(), 1);
}

#[tokio::test]
async fn access_time_and_record_size_are_verified_like_any_local_value() {
    for (setting, value) in [(Setting::Atime, "off"), (Setting::Recordsize, "1048576")] {
        let root = Fake::inventory(&["idle"]);
        let reviewed = plan(&root, "tank/media", setting, Some(value));
        after(&root, |doc| {
            set_source(doc, "tank/media", setting.name(), value, "LOCAL", "-")
        });
        let response = change(&root, &media(), reviewed).await;
        assert!(response.ok(), "{setting:?}: {response:?}");
        assert_eq!(
            root.commands(),
            [vec![
                "set".to_owned(),
                "--".into(),
                format!("{}={value}", setting.name()),
                "tank/media".into()
            ]]
        );
    }
}
