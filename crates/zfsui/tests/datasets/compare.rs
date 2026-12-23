use super::*;

const DATASET: &str = "tank/media/photos";
const FROM: &str = "tank/media/photos@a";
const TO: &str = "tank/media/photos@b";
const BOTH: &str = "from=tank/media/photos@a&to=tank/media/photos@b";
const LIVE: &str = "from=tank/media/photos@b&to=";

fn setup() -> Lab {
    let lab = start(Helper::Granting(Some(media())));
    let query = Query::Snapshots(DATASET.into());
    let listing = listing(&[FROM, TO]);
    lab.root.set(query.clone(), listing.clone());
    lab.recorder.replace(query, listing);
    lab.edit(Query::DatasetList, |doc| {
        let properties = &mut doc["datasets"][DATASET]["properties"];
        properties["mounted"]["value"] = json!("yes");
        properties["mountpoint"]["value"] = json!("/mnt/media/docs");
    });
    for (from, to, probe) in [(FROM, Some(TO), "diff-root"), (TO, None, "diff-live-root")] {
        let probe = common::lifecycle_probe(probe);
        lab.root.set(
            Query::Diff {
                from: from.into(),
                to: to.map(str::to_owned),
            },
            common::ok(probe["stdout"].as_str().unwrap().as_bytes()),
        );
    }
    lab
}

#[tokio::test]
async fn comparison_returns_a_bounded_list_of_relative_changes_without_an_apply_plan() {
    let lab = setup();
    let cookie = session(&lab.router).await;
    let (_, dataset) = text(
        &lab.router,
        "/datasets/tank/media/photos?tab=snapshots",
        Some(&cookie),
    )
    .await;
    assert!(dataset.contains(r#"data-form="compare""#));
    let (status, page) = lab.post("/changes/compare", Some(&cookie), BOTH).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    for line in [
        "Showing 1000 of 3008 changed paths",
        "Modified: report.txt",
        "Renamed: private.txt → renamed.txt",
        "Added: with space.txt",
        r"Added: with\nnewline.txt",
    ] {
        assert!(page.contains(line), "missing {line:?}");
    }
    assert!(!page.contains("/mnt/media/docs"));
    assert!(!page.contains("many/f3000"));
    assert!(!page.contains(r#"name="plan""#));
    let (status, page) = lab.post("/changes/compare", Some(&cookie), LIVE).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Removed: report.txt"));
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn comparison_refuses_foreign_snapshots_and_sanitizes_unsafe_native_output() {
    let lab = setup();
    let cookie = session(&lab.router).await;
    let (status, _) = lab
        .post(
            "/changes/compare",
            Some(&cookie),
            "from=tank/media/photos@a&to=tank/media@b",
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let query = Query::Diff {
        from: FROM.into(),
        to: Some(TO.into()),
    };
    for body in [
        "+\t/mnt/media/docs-other/hidden\n",
        "+\t/mnt/media/docs/../hidden\n",
        "+\t/mnt/media/docs/ok\ninvalid\n",
    ] {
        lab.root.set(query.clone(), common::ok(body.as_bytes()));
        let (status, page) = lab.post("/changes/compare", Some(&cookie), BOTH).await;
        assert!(!status.is_success());
        assert!(!page.contains("Added: hidden") && !page.contains("Added: ok"));
    }
    lab.root
        .set(query, Run::Error(zfsui::zpool::ReadError::Truncated));
    let (_, page) = lab.post("/changes/compare", Some(&cookie), BOTH).await;
    assert_eq!(reason(&page), "output_limit");
    assert!(lab.root.commands().is_empty());
}

#[tokio::test]
async fn large_names_stop_at_the_encoded_byte_limit_and_still_count_all_changes() {
    let lab = setup();
    let cookie = session(&lab.router).await;
    // Raw octal escapes in native output become escaped display text on the socket.
    let component = "\\0134".repeat(100);
    let path = [component.as_str(); 7].join("/");
    let data: String = (0..1000)
        .map(|id| format!("+\t/mnt/media/docs/{id}-{path}\n"))
        .collect();
    lab.root.set(
        Query::Diff {
            from: FROM.into(),
            to: Some(TO.into()),
        },
        common::ok(data.as_bytes()),
    );
    let (status, page) = lab.post("/changes/compare", Some(&cookie), BOTH).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("of 1000 changed paths. The result is truncated."));
    assert!(page.contains("Added: 0-") && !page.contains("Added: 999-"));
}

#[tokio::test]
async fn a_direct_comparison_cannot_expand_or_omit_the_grant() {
    use zfsui::dataset::Compare;
    use zfsui::helper::{self, DatasetOp, DatasetRequest, Payload, Reason};

    let lab = setup();
    let grant = media();
    let input = |from: &str| {
        serde_json::to_vec(&DatasetRequest::new(
            grant.clone(),
            DatasetOp::Compare(Compare {
                from: from.into(),
                to: None,
            }),
        ))
        .unwrap()
    };
    for (readonly, active, from, expected) in [
        (true, Some(&grant), FROM, Reason::ReadOnly),
        (false, None, FROM, Reason::NotGranted),
        (
            false,
            Some(&grant),
            "tank/media-old@daily",
            Reason::NotGranted,
        ),
    ] {
        let result =
            helper::handle(lab.root.as_ref(), readonly, &granted(active), &input(from)).await;
        assert_eq!(result.reason, Some(expected));
        assert_eq!(result.payload, Payload::None);
    }
}

#[tokio::test]
async fn a_slow_native_comparison_is_reported_as_timed_out() {
    let lab = setup();
    lab.root.set(
        Query::Diff {
            from: FROM.into(),
            to: Some(TO.into()),
        },
        Run::Error(zfsui::zpool::ReadError::TimedOut),
    );
    let cookie = session(&lab.router).await;
    let (status, page) = lab.post("/changes/compare", Some(&cookie), BOTH).await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert_eq!(reason(&page), "timed_out");
}
