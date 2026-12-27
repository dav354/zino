//! What maintains the invented NAS by itself.

use axum::http::StatusCode;

use super::Site;
use crate::common::nas::Trouble;
use zino_core::query::Query;

/// The rows that `source` gives, without markup.
fn rows(page: &str, source: &str) -> Vec<String> {
    let start = format!(r#"data-schedule="{source}""#);
    let rows = page.split(&start).skip(1);
    let plain = rows.map(|row| {
        let row = row.split("</tr>").next().unwrap();
        let texts = row
            .split('<')
            .filter_map(|part| part.split_once('>').map(|(_, text)| text));
        let words: Vec<_> = texts.flat_map(str::split_whitespace).collect();
        words.join(" ").replace(" : ", ": ")
    });
    plain.collect()
}

fn one(page: &str, source: &str) -> String {
    let found = rows(page, source);
    assert_eq!(found.len(), 1, "{source}: {found:?}");
    found.into_iter().next().unwrap()
}

#[tokio::test]
async fn every_kind_of_schedule_is_listed_with_its_source() {
    let site = Site::open().await;
    let (status, page) = site.get("/schedules").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!page.contains("role=\"alert\""));
    for (source, parts) in [
        (
            "zfs-trim-weekly@demo-media.timer",
            &["TRIM demo-media weekly", " OK "][..],
        ),
        (
            "zfs-scrub-monthly@demo-backup.timer",
            &["Scrub demo-backup monthly", "unknown: the host restarted"],
        ),
        (
            "usb-disk.timer",
            &[
                "Scrub demo-usb Sat *-*-* 03:00:00",
                "failed: Pool not imported",
                "External",
            ],
        ),
        (
            "/etc/cron.d/zfsutils-linux",
            &[
                "Scrub demo-media second Sunday of the month at 00:24",
                "cron keeps no result; the pool records its last run",
            ],
        ),
        (
            "/etc/smartd.conf",
            &[
                "Self-tests Disks",
                "short daily at 02:00, long on Saturday at 03:00",
            ],
        ),
    ] {
        let row = one(&page, source);
        for part in parts {
            assert!(row.contains(part), "{part}: {row}");
        }
    }
    let [homes, old] = rows(&page, "/etc/sanoid/sanoid.conf").try_into().unwrap();
    assert!(homes.contains("demo-media/homes and everything below"));
    assert!(
        homes.contains("keeps 24 hourly, 30 daily, 3 monthly"),
        "{homes}"
    );
    assert!(old.contains("Dataset missing /etc"), "{old}");
    assert!(!page.contains(r#"href="/datasets/demo-media/old""#));
}

#[tokio::test]
async fn the_api_names_states_and_leaves_unknown_times_empty() {
    let site = Site::open().await;
    let (status, body) = site.get("/api/v1/schedules").await;
    assert_eq!(status, StatusCode::OK);
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["gaps"], serde_json::json!([]));
    let all = body["schedules"].as_array().unwrap();
    let of = |path: &str| all.iter().find(|s| s["source"]["name"] == path).unwrap();
    let cron = of("/etc/cron.d/zfsutils-linux");
    assert_eq!(cron["target"]["pool"], "demo-media");
    assert_eq!(
        (&cron["work"], &cron["state"]),
        (&"scrub".into(), &"no_record".into())
    );
    // The pool records its running scrub, whoever started it.
    assert!(cron["last"].is_string() && cron["next"].is_null());
    let trim = of("zfs-trim-weekly@demo-media.timer");
    assert_eq!(trim["state"], "succeeded");
    assert!(trim["next"].as_str().unwrap().ends_with('Z'));
}

#[tokio::test]
async fn a_pool_and_a_dataset_show_only_their_own() {
    let site = Site::open().await;
    let (_, pool) = site.get("/pools/demo-backup").await;
    one(&pool, "zfs-scrub-monthly@demo-backup.timer");
    one(&pool, "/etc/smartd.conf");
    assert!(rows(&pool, "zfs-trim-weekly@demo-media.timer").is_empty());
    assert!(!pool.contains("data-lacking"));
    let tab = |dataset: &str| format!("/datasets/{dataset}?tab=schedules");
    let (_, child) = site.get(&tab("demo-media/homes/alex")).await;
    let row = one(&child, "/etc/sanoid/sanoid.conf");
    assert!(row.contains("demo-media/homes and everything below"));
    let (_, other) = site.get(&tab("demo-media/library")).await;
    assert!(other.contains("No schedule takes snapshots of this dataset."));
}

#[tokio::test]
async fn a_failed_reading_claims_nothing() {
    let site = Site::open().await;
    site.nas.trouble(Trouble {
        silent: vec![Query::ScheduleUnits],
        ..Trouble::default()
    });
    let (status, page) = site.get("/schedules").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Could not read the units of systemd"));
    for path in [
        "/pools/demo-media",
        "/datasets/demo-media/library?tab=schedules",
    ] {
        let (_, page) = site.get(path).await;
        assert!(
            page.contains("Could not read the units of systemd"),
            "{path}"
        );
        assert!(!page.contains("data-lacking"), "{path}");
    }
}
