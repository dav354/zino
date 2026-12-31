use super::*;

#[tokio::test]
async fn clones_holds_and_snapshot_space_appear_without_a_helper() {
    let lab = start(Helper::Absent);
    let cookie = session(&lab.router).await;
    lab.recorder.replace(
        Query::Snapshots("tank/media".into()),
        listing(&["tank/media@daily", "tank/media@keep"]),
    );
    lab.recorder.replace(
        Query::Dependencies("tank/media".into()),
        common::helper::dependencies(
            "tank/media",
            "11342623268545973122",
            "-",
            &[
                ("tank/media@daily", "tank/media/photos", 0),
                ("tank/media@keep", "-", 1),
            ],
        ),
    );
    let uri = "/datasets/tank/media?tab=snapshots";
    let (status, page) = text(&lab.router, uri, Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(r#"<tr data-holds="1">"#), "{page}");
    assert!(page.contains("<td>tank/media/photos</td>"));
    // The recording has no `used`.
    assert!(page.contains(r#"<td class="num">unknown</td>"#), "{page}");
    let (_, summary) = text(&lab.router, "/datasets/tank/media", Some(&cookie)).await;
    // A child's reservation can cost the parent more than the child's own `used`.
    for part in [
        "This dataset <b>8.0 KiB",
        "Children <b>32.0 KiB",
        "Snapshots <b>4.0 KiB",
        "Refreservation <b>4.0 KiB",
    ] {
        assert!(summary.contains(part), "{part}");
    }
    assert!(!page.contains("Could not read clones"));
    // The clone itself names its origin.
    lab.recorder.replace(
        Query::Dependencies("tank/media/photos".into()),
        common::helper::dependencies(
            "tank/media/photos",
            "8299729217290187709",
            "tank/media@daily",
            &[],
        ),
    );
    let (_, clone) = text(&lab.router, "/datasets/tank/media/photos", Some(&cookie)).await;
    // These parts no longer add up to this dataset's used space.
    assert!(clone.contains("Used <b>24.0 KiB"));
    assert!(!clone.contains("Children <b>"));
    let origin = clone.split(r#"data-property="origin""#).nth(1).unwrap();
    assert!(origin[..origin.find("</tr>").unwrap()].contains("tank/media@daily"));
}

#[tokio::test]
async fn unreadable_or_foreign_dependencies_are_unknown_not_absent() {
    let lab = start(Helper::Absent);
    let cookie = session(&lab.router).await;
    lab.recorder.replace(
        Query::Snapshots("tank/media".into()),
        listing(&["tank/media@daily"]),
    );
    for reply in [
        Run::Error(zino_core::zpool::ReadError::Denied),
        // The dataset was replaced after the inventory was read.
        common::helper::dependencies("tank/media", "42", "-", &[("tank/media@daily", "-", 1)]),
        // A record that does not belong to the selection is no proof of anything.
        common::helper::dependencies("tank/media/photos", "8299729217290187709", "-", &[]),
    ] {
        lab.recorder
            .replace(Query::Dependencies("tank/media".into()), reply);
        for tab in ["overview", "snapshots"] {
            let uri = format!("/datasets/tank/media?tab={tab}");
            let (status, page) = text(&lab.router, &uri, Some(&cookie)).await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                page.contains("Could not read clones, holds and encryption"),
                "{page}"
            );
            assert_eq!(
                page.contains(r#"<tr data-holds="unknown">"#),
                tab == "snapshots"
            );
            assert!(!page.contains(r#"data-property="usedbysnapshots""#));
        }
    }
}
