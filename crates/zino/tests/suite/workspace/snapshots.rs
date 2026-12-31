//! Snapshots of the invented NAS that a schedule takes and deletes.

use axum::http::StatusCode;

use super::schedules::one;
use super::{Site, lab};
use crate::common::router::{session, text};
use zino_core::schedule::policy::Policies;
use zino_core::schedule::snapshots::{CONFIG, SERVICE, TIMER};

const FORM: &str = "/schedules/snapshots";
const MEDIA: &str = "demo-media/library";
const DAY: u64 = 24 * 60 * 60;
const DONE: &str = "Done: change snapshot schedule of demo-media/library";

async fn review(site: &Site, dataset: &str, rest: &str) -> (StatusCode, String) {
    site.post(FORM, &format!("dataset={dataset}&{rest}")).await
}

async fn apply(site: &Site, page: &str, confirm: &str) -> (StatusCode, String) {
    let plan = page.split(r#"name="plan" value=""#).nth(1).unwrap();
    let plan = plan.split('"').next().unwrap();
    let body = format!("plan={plan}&confirm={confirm}");
    site.post(&format!("{FORM}/apply"), &body).await
}

async fn set(site: &Site, rest: &str) {
    let (_, page) = review(site, MEDIA, rest).await;
    let (status, page) = apply(site, &page, MEDIA).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains(DONE), "{page}");
}

fn policies(site: &Site) -> Policies {
    site.nas.snapshots(|snapshots| snapshots.policies())
}

#[tokio::test]
async fn a_new_policy_is_explained_reviewed_and_listed() {
    let site = Site::open().await;
    let (_, tab) = site.get(&format!("/datasets/{MEDIA}?tab=schedules")).await;
    let link = format!(r#"href="{FORM}?dataset={MEDIA}""#);
    assert!(tab.contains(&link), "{tab}");
    assert!(tab.contains("No schedule takes snapshots of this dataset."));

    let (status, form) = site.get(&format!("{FORM}?dataset={MEDIA}")).await;
    assert_eq!(status, StatusCode::OK);
    for part in [
        "<h1>Snapshots of demo-media/library</h1>",
        r#"value="24h 30d 3m""#,
        "Keeps 24 hourly, 30 daily and 3 monthly. The oldest goes back 3 months.",
        "At most 57 snapshots.",
    ] {
        assert!(form.contains(part), "{part}: {form}");
    }
    // There is nothing to end.
    assert!(!form.contains(r#"<option value="off""#), "{form}");

    let (status, page) = review(&site, MEDIA, "keep=24h+7d&recursive=on").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    for part in [
        "sanoid checks the new file first.",
        "+ [demo-media/library]",
        "+ recursive = zfs",
        "+ hourly = 24",
        "+ ExecStart=/usr/sbin/sanoid --configdir /etc/sanoid/zino",
        "/usr/bin/systemctl enable --now -- zino-snapshots.timer",
        "Covers demo-media/library",
        "This goes on without Zino.",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    assert!(!page.contains("to confirm"), "{page}");
    assert!(site.nas.ran().is_empty());

    let (_, page) = apply(&site, &page, "").await;
    assert!(page.contains(DONE), "{page}");
    assert!(policies(&site).get(MEDIA).unwrap().recursive);
    for path in ["/schedules", "/datasets/demo-media/library?tab=schedules"] {
        let (_, page) = site.get(path).await;
        let row = one(&page, TIMER);
        assert!(
            row.contains("Snapshots demo-media/library and everything below"),
            "{row}"
        );
        assert!(row.contains("keeps 24 hourly and 7 daily"), "{row}");
        assert!(
            row.contains("not run yet") && !row.contains("External"),
            "{row}"
        );
        assert!(page.contains(&link), "{page}");
    }
    let (_, api) = site.get("/api/v1/schedules").await;
    assert!(
        api.contains(r#""source":{"name":"zino-snapshots.timer","type":"timer"}"#),
        "{api}"
    );
}

#[tokio::test]
async fn an_unclear_text_stays_in_the_form() {
    let site = Site::open().await;
    for (typed, wrong) in [
        ("24h+30", "“30” is not clear."),
        ("1d+2d", "There are two counts for daily snapshots."),
        ("1001h", "“1001h” is more than 1000."),
        ("", "Keep at least one snapshot"),
    ] {
        let (status, page) = review(&site, MEDIA, &format!("keep={typed}&recursive=on")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{typed}");
        assert!(page.contains(wrong), "{typed}: {page}");
        assert!(
            page.contains(&format!(r#"value="{}""#, typed.replace('+', " "))),
            "{page}"
        );
        assert!(page.contains("checked"), "{page}");
        let body = format!("dataset={MEDIA}&keep={typed}");
        let (_, live) = site.post(&format!("{FORM}/runs"), &body).await;
        assert!(live.contains(wrong), "{typed}: {live}");
    }
    let (_, live) = site
        .post(
            &format!("{FORM}/runs"),
            "dataset=demo-media&keep=7d&recursive=on",
        )
        .await;
    assert!(
        live.contains("datasets with up to 7 snapshots each"),
        "{live}"
    );
    let (_, live) = site
        .post(&format!("{FORM}/runs"), "dataset=demo-media&keep=7d")
        .await;
    assert!(live.contains("Left out: "), "{live}");
}

#[tokio::test]
async fn what_the_next_run_deletes_is_named_and_confirmed() {
    let site = Site::open().await;
    for (name, ago, holds) in [
        ("autosnap_old_daily", 40 * DAY, 0),
        ("autosnap_held_daily", 41 * DAY, 1),
        ("autosnap_new_daily", DAY / 2, 0),
        ("autosnap_newer_daily", 60, 0),
        ("before-upgrade", 400 * DAY, 0),
    ] {
        site.nas.old_snapshot(MEDIA, name, ago, holds);
    }
    let (_, page) = review(&site, MEDIA, "keep=2d").await;
    for part in [
        "Deleted at the next run: demo-media/library@autosnap_old_daily",
        "Too old, but stays because of a hold: demo-media/library@autosnap_held_daily",
        "Falls under the policy: demo-media/library@autosnap_new_daily",
        "Type <code>demo-media/library</code> to confirm",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    assert!(!page.contains("before-upgrade"), "{page}");

    // The wrong name changes nothing and asks again.
    let (_, page) = apply(&site, &page, "demo-media").await;
    assert!(page.contains("The typed name did not match."), "{page}");
    assert!(policies(&site).is_empty());
    let (_, page) = apply(&site, &page, MEDIA).await;
    assert!(page.contains(DONE), "{page}");

    // Fewer than before needs the name as well, more does not.
    let (_, page) = review(&site, MEDIA, "keep=1d").await;
    assert!(page.contains("Keeps fewer than before: daily."), "{page}");
    assert!(
        page.contains("to confirm") && !page.contains("Falls under"),
        "{page}"
    );
    assert!(
        page.contains("- daily = 2") && page.contains("+ daily = 1"),
        "{page}"
    );
    let (_, page) = review(&site, MEDIA, "keep=60d").await;
    assert!(!page.contains("to confirm"), "{page}");
}

#[tokio::test]
async fn ending_a_policy_leaves_its_snapshots() {
    let site = Site::open().await;
    site.nas.old_snapshot(MEDIA, "autosnap_a_daily", DAY, 0);
    set(&site, "keep=7d").await;
    let (_, form) = site.get(&format!("{FORM}?dataset={MEDIA}")).await;
    assert!(
        form.contains(r#"value="7d""#) && form.contains(r#"<option value="off""#),
        "{form}"
    );
    let (_, page) = review(&site, MEDIA, "keep=off").await;
    for part in [
        "1 snapshot stays, and nothing deletes it any more.",
        "It was the last policy",
        "- [demo-media/library]",
        "systemctl disable --now -- zino-snapshots.timer",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    assert!(!page.contains("to confirm"), "{page}");
    let (_, page) = apply(&site, &page, "").await;
    assert!(page.contains(DONE), "{page}");
    assert!(policies(&site).is_empty());
    let (_, page) = site.get("/schedules").await;
    assert!(!page.contains(TIMER), "{page}");
}

#[tokio::test]
async fn other_tools_and_names_that_do_not_work_are_named() {
    let site = Site::open().await;
    // The packaged configuration covers the homes.
    let (_, form) = site.get(&format!("{FORM}?dataset=demo-media/homes")).await;
    let (_, page) = review(&site, "demo-media", "keep=7d&recursive=on").await;
    for page in [&form, &page] {
        assert!(
            page.contains("/etc/sanoid/sanoid.conf for demo-media/homes: keeps"),
            "{page}"
        );
        assert!(page.contains("the shorter retention wins"), "{page}");
    }
    // Without what is below it nothing overlaps.
    let (_, page) = review(&site, "demo-media", "keep=7d").await;
    assert!(!page.contains("shorter retention"), "{page}");

    set(&site, "keep=7d&recursive=on").await;
    let (status, page) = review(&site, "demo-media", "keep=7d&recursive=on").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        page.contains("The policy of demo-media/library covers the same snapshots."),
        "{page}"
    );

    let (status, page) = review(&site, "demo-media/nobody", "keep=7d").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{page}");
}

#[tokio::test]
async fn the_page_of_all_schedules_asks_for_the_dataset_first() {
    let site = Site::open().await;
    let (_, page) = site.get("/schedules").await;
    assert!(page.contains(r#"href="/schedules/snapshots""#), "{page}");
    set(&site, "keep=7d&recursive=on").await;
    let (_, page) = site.get(FORM).await;
    assert!(
        page.contains(r#"<select name="dataset" required>"#),
        "{page}"
    );
    assert!(
        page.contains(r#"<option value="demo-media/library">"#),
        "{page}"
    );

    // Without sanoid nothing is offered, but the policy can still end.
    site.nas.snapshots(|snapshots| snapshots.missing = true);
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let (_, page) = site.get("/schedules").await;
    assert!(!page.contains(r#"href="/schedules/snapshots""#), "{page}");
    one(&page, TIMER);
    let (status, page) = review(&site, MEDIA, "keep=off").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let (_, page) = review(&site, MEDIA, "keep=3d").await;
    assert!(page.contains("sanoid is not installed."), "{page}");
}

#[tokio::test]
async fn a_policy_without_its_snapshot_or_its_dataset_is_no_success() {
    let site = Site::open().await;
    set(&site, "keep=7d").await;
    let old = |site: &Site| {
        site.nas.snapshots(|snapshots| {
            snapshots.changed = snapshots.changed.map(|at| at - 9 * DAY);
        });
    };
    old(&site);
    let row = async || {
        tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
        one(&site.get("/schedules").await.1, TIMER)
    };
    let missing = row().await;
    assert!(
        missing.contains("failed: a snapshot that was due is missing"),
        "{missing}"
    );
    let (_, page) = site.get("/").await;
    assert!(page.contains("New snapshots may be missing."), "{page}");
    site.nas.old_snapshot(MEDIA, "autosnap_a_daily", 60, 0);
    let good = row().await;
    assert!(good.contains(" OK "), "{good}");

    // Someone writes the file by hand.
    site.nas.snapshots(|snapshots| {
        snapshots.config = snapshots
            .config
            .as_ref()
            .map(|text| format!("{text}monthly = 1\n"));
    });
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let (_, page) = site.get("/schedules").await;
    assert!(one(&page, CONFIG).contains("External"), "{page}");
    let (_, page) = review(&site, MEDIA, "keep=3d").await;
    assert!(page.contains("changed"), "{page}");
}

#[tokio::test]
async fn a_dataset_that_goes_leaves_a_policy_that_can_end() {
    let site = Site::open().await;
    assert!(site.nas.by_hand("create -- demo-media/short"));
    let (_, page) = review(&site, "demo-media/short", "keep=7d").await;
    apply(&site, &page, "").await;
    let body = "action=destroy_dataset&name=demo-media/short";
    let (_, page) = site.post("/changes/destructive", body).await;
    assert!(
        page.contains("The snapshot policy of demo-media/short stays"),
        "{page}"
    );
    assert!(site.nas.by_hand("destroy -- demo-media/short"));
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let (_, page) = site.get("/schedules").await;
    assert!(one(&page, TIMER).contains("Dataset missing"), "{page}");
    let (_, form) = site.get(&format!("{FORM}?dataset=demo-media/short")).await;
    assert!(
        form.contains("Dataset missing") && form.contains(r#"name="keep" value="off""#),
        "{form}"
    );

    // Another one with the same name is not the one that the policy was made for.
    assert!(site.nas.by_hand("create -- demo-media/short"));
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let (_, page) = site.get("/schedules").await;
    assert!(
        one(&page, TIMER).contains("another dataset has this name now"),
        "{page}"
    );
    let (_, page) = review(&site, "demo-media/short", "keep=7d").await;
    assert!(page.contains("+ # GUID "), "{page}");
}

#[tokio::test]
async fn a_failed_step_brings_the_former_state_back() {
    let site = Site::open().await;
    let (_, page) = review(&site, MEDIA, "keep=7d").await;
    site.nas.snapshots(|snapshots| snapshots.refuses = true);
    let (status, page) = apply(&site, &page, "").await;
    assert_ne!(status, StatusCode::OK);
    assert!(page.contains("The schedule is as it was."), "{page}");
    assert!(policies(&site).is_empty());
    assert!(
        site.nas
            .snapshots(|snapshots| !snapshots.files.contains_key(SERVICE))
    );
}

#[tokio::test]
async fn without_the_grant_no_form_opens() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let path = format!("{FORM}?dataset=tank/media");
    let (status, page) = text(&lab.router, &path, Some(&cookie)).await;
    assert_ne!(status, StatusCode::OK);
    assert!(page.contains("--schedules"), "{page}");
}
