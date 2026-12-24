use super::*;
use zino_core::change::PropertyAction;

fn action(value: Option<&str>) -> PropertyAction {
    value.map_or(PropertyAction::Inherit, |v| PropertyAction::Set(v.into()))
}

mod reset;

pub(super) fn settable_now(
    root: &Fake,
) -> std::collections::BTreeMap<String, zino_core::dataset::Settable> {
    let reading = root.reading(&Query::Settable);
    zino_core::dataset::settable(reading.capture()).unwrap()
}

fn plan(root: &Fake, dataset: &str, setting: Setting, value: Option<&str>) -> PropertyChange {
    PropertyChange::plan(&settable_now(root), dataset, setting, action(value)).unwrap()
}

/// Root's settable reading after the next `zfs` command.
fn after(root: &Fake, edit: impl FnOnce(&mut serde_json::Value)) {
    let Run::Success { stdout, .. } = root.reading(&Query::Settable) else {
        panic!()
    };
    let mut doc = serde_json::from_slice(&stdout).unwrap();
    edit(&mut doc);
    root.after(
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

fn zstd(root: &Fake) -> PropertyChange {
    plan(root, "tank/media", Setting::Compression, Some("zstd"))
}

fn megabyte_records(root: &Fake) -> PropertyChange {
    plan(root, "tank/media", Setting::Recordsize, Some("1048576"))
}

fn disable(root: &Fake, feature: &str) {
    root.edit(Query::PoolFeatures, |doc| {
        doc["pools"]["tank"]["properties"][feature]["value"] = json!("disabled");
    });
}

fn compression(root: &Fake, dataset: &str, value: &str, source: &str) {
    root.edit(Query::Settable, |doc| {
        set_source(doc, dataset, "compression", value, source, "-")
    });
}

/// Change the root's readings before (`setup`) or after (`later`) the plan was reviewed.
struct Refused {
    case: &'static str,
    setup: fn(&Fake),
    plan: fn(&Fake) -> PropertyChange,
    later: fn(&Fake),
    reason: Reason,
}

#[tokio::test]
async fn property_plans_are_refused_before_any_command() {
    let base = Refused {
        case: "",
        setup: |_| (),
        plan: zstd,
        later: |_| (),
        reason: Reason::Stale,
    };
    let cases = [
        Refused {
            case: "the ancestor's value changed after review",
            later: |root| compression(root, "tank", "zstd", "LOCAL"),
            ..base
        },
        Refused {
            case: "only a descendant's source changed",
            later: |root| compression(root, "tank/media/photos", "lz4", "LOCAL"),
            ..base
        },
        Refused {
            case: "a received value in the chain",
            setup: |root| compression(root, "tank/media/photos", "lz4", "RECEIVED"),
            reason: Reason::Unsupported,
            ..base
        },
        Refused {
            case: "the value is already set",
            plan: |root| plan(root, "tank/media", Setting::Quota, Some("134217728")),
            reason: Reason::NotAllowed,
            ..base
        },
        Refused {
            case: "the value is already inherited",
            plan: |root| plan(root, "tank/media", Setting::Compression, None),
            reason: Reason::NotAllowed,
            ..base
        },
        Refused {
            case: "the compression feature is disabled",
            setup: |root| disable(root, "feature@zstd_compress"),
            reason: Reason::Unsupported,
            ..base
        },
        Refused {
            case: "the LZ4 feature is disabled",
            setup: |root| disable(root, "feature@lz4_compress"),
            plan: |root| plan(root, "tank/media", Setting::Compression, Some("lz4")),
            reason: Reason::Unsupported,
            ..base
        },
        Refused {
            case: "the large block feature is disabled",
            setup: |root| disable(root, "feature@large_blocks"),
            plan: megabyte_records,
            reason: Reason::Unsupported,
            ..base
        },
        Refused {
            case: "the pool is read-only",
            setup: |root| {
                root.edit(Query::PoolFeatures, |doc| {
                    doc["pools"]["tank"]["properties"]["readonly"]["value"] = json!("on");
                })
            },
            reason: Reason::Unsupported,
            ..base
        },
        Refused {
            case: "the dataset is outside the grant",
            plan: |root| plan(root, "tank", Setting::Atime, Some("off")),
            reason: Reason::NotGranted,
            ..base
        },
        Refused {
            case: "an unsupported value",
            plan: |root| PropertyChange {
                action: PropertyAction::Set("gzip-9".into()),
                ..zstd(root)
            },
            reason: Reason::BadRequest,
            ..base
        },
        Refused {
            case: "an option instead of a dataset",
            plan: |root| PropertyChange {
                dataset: "-r".into(),
                ..zstd(root)
            },
            reason: Reason::BadRequest,
            ..base
        },
        Refused {
            case: "one dataset listed twice",
            plan: |root| {
                let mut forged = zstd(root);
                forged.rows.push(forged.rows[2].clone());
                forged
            },
            reason: Reason::BadRequest,
            ..base
        },
        Refused {
            case: "a dataset outside the changed branch",
            plan: |root| {
                let mut forged = zstd(root);
                forged.rows[2].name = "tank/volume".into();
                forged
            },
            reason: Reason::BadRequest,
            ..base
        },
        Refused {
            case: "the properties cannot be read",
            later: |root| root.set(Query::Settable, Run::Error(ReadError::Denied)),
            reason: Reason::StatusFailed,
            ..base
        },
    ];
    for Refused {
        case,
        setup,
        plan,
        later,
        reason,
    } in cases
    {
        let root = Fake::inventory(&["idle"]);
        setup(&root);
        let reviewed = plan(&root);
        later(&root);
        let response = change(&root, &media(), reviewed).await;
        assert_eq!(response.reason, Some(reason), "{case}");
        assert!(root.commands().is_empty(), "{case}");
    }
}

#[tokio::test]
async fn a_record_size_above_the_hosts_limit_is_refused() {
    for limit in [None, Some(524_288)] {
        let root = Fake::inventory(&["idle"]).max_recordsize(limit);
        let large = megabyte_records(&root);
        let response = change(&root, &media(), large).await;
        assert_eq!(response.reason, Some(Reason::Unsupported), "{limit:?}");
        assert!(root.commands().is_empty());
    }
    let root = Fake::inventory(&["idle"]).max_recordsize(Some(1 << 20));
    let largest = megabyte_records(&root);
    change(&root, &media(), largest).await;
    assert_eq!(root.commands().len(), 1, "the limit itself is allowed");
    let root = Fake::inventory(&["idle"]);
    let mut huge = megabyte_records(&root);
    huge.action = PropertyAction::Set("16777216".into());
    change(&root, &media(), huge).await;
    assert_eq!(root.commands().len(), 1, "the largest of OpenZFS");
}

#[tokio::test]
async fn a_property_plan_cannot_change_its_target_or_grant() {
    let root = Fake::inventory(&["idle"]);
    // A forged row for a property the volume does not have.
    let forged = PropertyChange {
        setting: Setting::Atime,
        action: PropertyAction::Set("off".into()),
        ..plan(&root, "tank/volume", Setting::Compression, Some("zstd"))
    };
    let response = change(&root, &whole_tank(), forged).await;
    assert_eq!(response.reason, Some(Reason::Stale));
    // A plan made under another grant than the helper's.
    let request = DatasetRequest::new(whole_tank(), DatasetOp::Property(zstd(&root)));
    let body = serde_json::to_vec(&request).unwrap();
    let other = helper::handle(&root, false, &granted(Some(&media())), &body).await;
    assert_eq!(other.reason, Some(Reason::NotGranted));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_native_refusal_reports_the_rows_without_success() {
    let root = Fake::inventory(&["idle"]).failing();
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
