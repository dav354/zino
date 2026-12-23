use super::*;

/// Local compression on `tank/media` and its child, and the plan to reset both.
fn overridden() -> (Fake, PropertyChange) {
    let root = Fake::inventory(&["idle"]);
    root.edit(Query::Settable, |doc| {
        set_source(doc, "tank/media", "compression", "zstd", "LOCAL", "-");
        set_source(doc, "tank/media/photos", "compression", "off", "LOCAL", "-");
    });
    let reset = PropertyChange::plan(
        &settable_now(&root),
        "tank/media",
        Setting::Compression,
        PropertyAction::Reset,
    )
    .unwrap();
    (root, reset)
}

#[tokio::test]
async fn a_reset_removes_every_local_value_below_the_dataset() {
    let (root, reset) = overridden();
    assert_eq!(
        reset
            .affected()
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["tank/media/photos"]
    );
    after(&root, |doc| {
        set_source(doc, "tank/media", "compression", "lz4", "INHERITED", "tank");
        set_source(
            doc,
            "tank/media/photos",
            "compression",
            "lz4",
            "INHERITED",
            "tank",
        );
    });
    let response = change(&root, &media(), reset).await;
    assert!(response.ok(), "{response:?}");
    assert_eq!(
        root.commands(),
        [["inherit", "-r", "--", "compression", "tank/media"]]
    );
}

#[tokio::test]
async fn a_reset_that_leaves_a_local_descendant_is_unverified() {
    let (root, reset) = overridden();
    after(&root, |doc| {
        set_source(doc, "tank/media", "compression", "lz4", "INHERITED", "tank");
    });
    assert_eq!(
        change(&root, &media(), reset).await.reason,
        Some(Reason::Unverified)
    );
}

#[tokio::test]
async fn a_reset_needs_local_values_an_inheritable_property_and_no_value() {
    let plain = Fake::inventory(&["idle"]);
    let settable = settable_now(&plain);
    let reset =
        |setting| PropertyChange::plan(&settable, "tank/media", setting, PropertyAction::Reset);
    let nothing = reset(Setting::Atime).unwrap();
    assert_eq!(
        change(&plain, &media(), nothing).await.reason,
        Some(Reason::NotAllowed)
    );
    assert!(reset(Setting::Quota).is_none());
    let mut forged = json!(DatasetRequest::new(
        media(),
        DatasetOp::Property(reset(Setting::Atime).unwrap())
    ));
    forged["op"]["property"]["value"] = json!("off");
    assert_eq!(
        helper::handle(
            &plain,
            false,
            &granted(Some(&media())),
            &serde_json::to_vec(&forged).unwrap()
        )
        .await
        .reason,
        Some(Reason::BadRequest)
    );
}
