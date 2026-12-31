//! Self-tests of the disks of the invented NAS.

use axum::http::StatusCode;

use super::schedules::one;
use super::{Site, lab};
use crate::common::router::{session, text};
use zino_core::schedule::selftest::Test::{Long, Short};

const FORM: &str = "/schedules/self-tests";
/// The date of Zino's unit file for the long test.
const ON: &str = "work=long&when=*-*-15+00:00";
const OFF: &str = "work=long&when=off";
const SHORT: &str = "work=short&when=Mon+*-*-01..14,18..31+00:00";
const TIMERS: &str = "zino-selftest-long@*.timer";
const DONE: &str = "Done: change long self-test";

async fn review(site: &Site, body: &str) -> (StatusCode, String) {
    site.post(FORM, body).await
}

async fn apply(site: &Site, page: &str) -> (StatusCode, String) {
    let plan = page.split(r#"name="plan" value=""#).nth(1).unwrap();
    let plan = plan.split('"').next().unwrap();
    let path = format!("{FORM}/apply");
    site.post(&path, &format!("plan={plan}")).await
}

async fn switch(site: &Site, body: &str) {
    let (_, page) = review(site, body).await;
    let (status, page) = apply(site, &page).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Done: change "), "{page}");
}

#[tokio::test]
async fn the_review_names_the_disks_the_dates_and_the_files() {
    let site = Site::open().await;
    let (status, form) = site
        .get(&format!("{FORM}?pool=demo-media&work=short"))
        .await;
    assert_eq!(status, StatusCode::OK);
    let smartd =
        "smartd already plans self-tests: short daily at 02:00, long on Saturday at 03:00.";
    for part in [
        "<h1>Short self-test</h1>",
        r#"<option value="Mon *-*-01..14,18..31 00:00" selected>Weekly, not from the 15th to the 17th</option>"#,
        r#"<option value="off">Off</option>"#,
        r#"name="work" value="short""#,
        "Next runs of <code>Mon *-*-01..14,18..31 00:00:00</code>",
        "Each run starts up to an hour later",
        "<td>ata-Invented_disk_EXAMPLE1000</td>",
        smartd,
    ] {
        assert!(form.contains(part), "{part}: {form}");
    }
    let (_, form) = site.get(&format!("{FORM}?pool=demo-media&work=long")).await;
    assert!(form.contains(r#"<option value="*-*-15 00:00" selected>Monthly</option>"#));

    let (status, page) = review(&site, &format!("pool=demo-media&{ON}")).await;
    assert_eq!(status, StatusCode::OK);
    for part in [
        smartd,
        "+ ExecStart=:/usr/sbin/smartctl -t long /dev/disk/by-id/%I",
        "/usr/bin/systemctl daemon-reload\n/usr/bin/systemctl enable --now -- &#39;zino-selftest-long@ata\\x2dInvented_disk_EXAMPLE1000.timer&#39;",
        "Next runs of <code>*-*-15 00:00:00</code>",
        "Each run starts up to six hours later",
        "Left out, because they cannot test themselves: nvme-Invented_disk_EXAMPLE1008.",
        // It sleeps.
        "Included, although they do not say now whether they can test themselves: ata-Invented_disk_EXAMPLE1001.",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    // The date of the unit file needs no other file, and the short test stays out of it.
    for part in ["zino.conf", "can begin while", "zino-selftest-short"] {
        assert!(!page.contains(part), "{part}: {page}");
    }
    assert!(site.nas.ran().is_empty());

    // Someone enables one of the timers meanwhile.
    let long = Long.unit("ata-Invented_disk_EXAMPLE1000", "timer");
    site.nas.self_tests(|tests| tests.enabled.insert(long));
    let (_, page) = apply(&site, &page).await;
    assert!(page.contains("changed after the preview"), "{page}");
    assert!(site.nas.ran().is_empty());
}

#[tokio::test]
async fn each_test_is_a_schedule_of_its_own() {
    let site = Site::open().await;
    let (_, page) = site.get("/pools/demo-media").await;
    for (work, label) in [("short", "Short self-test"), ("long", "Long self-test")] {
        let link = format!(r#"href="{FORM}?pool=demo-media&#38;work={work}""#);
        assert!(page.contains(&link), "{link}: {page}");
        assert!(page.contains(label), "{page}");
    }
    switch(&site, &format!("pool=demo-media&{SHORT}")).await;
    switch(&site, &format!("pool=demo-media&{ON}")).await;
    let short = "zino-selftest-short@*.timer";
    let (_, page) = site.get("/schedules").await;
    let row = one(&page, short);
    assert!(row.contains("Short self-test demo-media") && row.contains("weekly, on 6 of 7"));
    let row = one(&page, TIMERS);
    assert!(row.contains("Long self-test demo-media") && row.contains("monthly, on 6 of 7"));
    let (_, body) = site.get("/api/v1/schedules").await;
    for work in ["short_self_test", "long_self_test"] {
        assert!(body.contains(&format!(r#""work":"{work}""#)), "{body}");
    }

    // With the short test still on, something tests the disks.
    let (_, page) = review(&site, &format!("pool=demo-media&{OFF}")).await;
    assert!(!page.contains("nothing tests these disks"), "{page}");
    assert!(apply(&site, &page).await.1.contains(DONE));
    let (_, page) = site.get("/schedules").await;
    assert!(!page.contains(TIMERS) && one(&page, short).contains("on 6 of 7"));
}

#[tokio::test]
async fn a_schedule_shows_only_what_the_disks_record() {
    let site = Site::open().await;
    switch(&site, &format!("pool=demo-media&{ON}")).await;
    for path in ["/schedules", "/pools/demo-media"] {
        let (_, page) = site.get(path).await;
        let row = one(&page, TIMERS);
        for part in [
            "Long self-test demo-media",
            "monthly, on 6 of 7 disks",
            "the page of each disk shows its tests",
        ] {
            assert!(row.contains(part), "{part}: {row}");
        }
        assert!(!row.contains("External") && !row.contains(" OK "), "{row}");
        assert!(page.contains(r#"href="/schedules/self-tests?pool=demo-media&#38;work=long""#));
    }
    let (_, page) = review(&site, &format!("pool=demo-media&{ON}")).await;
    assert!(page.contains("already have this schedule"), "{page}");

    // The unit ended well, but the log of the disk names a failed test.
    let site = Site::open().await;
    switch(&site, &format!("pool=demo-media&{ON}")).await;
    let disk = "/dev/sdc1".to_owned();
    site.nas.self_tests(|tests| tests.bad_logs.insert(disk));
    site.get("/schedules").await;
    site.get("/api/v1/temperatures").await;
    let (_, page) = site.get("/schedules").await;
    let row = one(&page, TIMERS);
    assert!(
        row.contains("failed: a disk reports a failed test"),
        "{row}"
    );
    let (_, body) = site.get("/api/v1/schedules").await;
    assert!(body.contains(r#""state":"failed_in_log""#), "{body}");
    // It was a long one.
    switch(&site, &format!("pool=demo-media&{SHORT}")).await;
    let (_, page) = site.get("/schedules").await;
    let row = one(&page, "zino-selftest-short@*.timer");
    assert!(!row.contains("failed"), "{row}");

    // A test that did not even start.
    let site = Site::open().await;
    switch(&site, &format!("pool=demo-media&{ON}")).await;
    let service = Long.unit("ata-Invented_disk_EXAMPLE1000", "service");
    site.nas.self_tests(|tests| tests.failed.insert(service));
    let (_, page) = site.get("/schedules").await;
    let row = one(&page, TIMERS);
    assert!(row.contains("failed: a test did not start"), "{row}");
}

#[tokio::test]
async fn a_disk_that_is_gone_stays_listed_until_someone_ends_its_schedule() {
    let site = Site::open().await;
    switch(&site, &format!("pool=demo-media&{ON}")).await;
    let old = "ata-Invented_disk_EXAMPLE1002";
    let service = Long.unit(old, "service");
    site.nas.self_tests(|tests| {
        tests.names.retain(|_, disk| disk != "sdc");
        tests
            .names
            .insert("ata-Invented_disk_NEW".into(), "sdc".into());
        tests.failed.insert(service);
    });
    let (_, page) = site.get("/schedules").await;
    let row = page
        .split(&format!("Change Long self-test of {old}"))
        .nth(1);
    let row = row.unwrap().split("</tr>").next().unwrap();
    assert!(row.contains("Disk missing"), "{row}");
    assert!(page.contains("on 5 of 7 disks"), "{page}");
    // The new one gets nothing silently.
    let (_, form) = site.get(&format!("{FORM}?pool=demo-media&work=long")).await;
    let new = form.split("ata-Invented_disk_NEW</td>").nth(1).unwrap();
    assert!(new.trim_start().starts_with("<td>off</td>"), "{form}");

    let (status, form) = site.get(&format!("{FORM}?disk={old}&work=long")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(form.contains("Disk missing") && form.contains(r#"name="when" value="off""#));
    assert!(!form.contains("data-prefill"), "{form}");
    let (_, page) = review(&site, &format!("disk={old}&{ON}")).await;
    assert!(page.contains("nothing is planned for this disk"), "{page}");
    switch(&site, &format!("disk={old}&{OFF}")).await;
    let (_, page) = site.get("/schedules").await;
    // The task list still names it.
    assert!(
        !page.contains(&format!("Long self-test of {old}")),
        "{page}"
    );
    assert!(site.nas.self_tests(|tests| tests.failed.is_empty()));
    assert_eq!(site.nas.self_tests(|tests| tests.files.len()), 2);

    switch(&site, &format!("pool=demo-media&{OFF}")).await;
    assert_eq!(site.nas.self_tests(|tests| tests.files.len()), 0);
    let (_, page) = site.get("/schedules").await;
    assert!(!page.contains(TIMERS), "{page}");
}

#[tokio::test]
async fn a_disk_that_fails_is_named() {
    let site = Site::open().await;
    let broken = "ata-Invented_disk_EXAMPLE1003";
    site.nas
        .self_tests(|tests| tests.broken.insert(broken.into()));
    let (_, page) = review(&site, &format!("pool=demo-media&{ON}")).await;
    let (_, page) = apply(&site, &page).await;
    assert!(page.contains("Not done: change long self-test"), "{page}");
    assert!(page.contains(&format!("<li>{broken}</li>")), "{page}");
    let (_, page) = site.get("/schedules").await;
    assert!(page.contains("on 5 of 7 disks"), "{page}");
}

#[tokio::test]
async fn files_changed_by_hand_or_left_over_are_named() {
    let site = Site::open().await;
    switch(&site, &format!("pool=demo-backup&{ON}")).await;
    site.nas.self_tests(|tests| {
        tests.enabled.clear();
        tests.active.clear();
    });
    let (_, form) = site
        .get(&format!("{FORM}?pool=demo-backup&work=long"))
        .await;
    assert!(form.contains("No timer uses the unit files"), "{form}");
    let (_, page) = review(&site, &format!("pool=demo-backup&{OFF}")).await;
    assert!(page.contains("- ExecStart=:/usr/sbin/smartctl"), "{page}");
    assert!(!page.contains("nothing tests these disks"), "{page}");

    site.nas.self_tests(|tests| {
        for text in tests.files.values_mut() {
            text.push_str("# mine\n");
        }
    });
    let (status, page) = review(&site, &format!("pool=demo-backup&{ON}")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        page.contains("by hand, so Zino leaves them alone"),
        "{page}"
    );
}

#[tokio::test]
async fn the_page_of_all_schedules_asks_for_the_pool_first() {
    let site = Site::open().await;
    let (_, page) = site.get("/schedules").await;
    let link = r#"href="/schedules/self-tests?work=short""#;
    assert!(page.contains(link), "{page}");
    let (status, form) = site.get(&format!("{FORM}?work=short")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(form.contains(r#"<option value="demo-backup">demo-backup</option>"#));
    assert!(form.contains(r#"name="work" value="short""#), "{form}");
    let (status, _) = site.get(&format!("{FORM}?pool=gone&work=short")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for wrong in ["", "?pool=demo-backup", "?pool=demo-backup&work=offline"] {
        let (status, _) = site.get(&format!("{FORM}{wrong}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{wrong}");
    }
}

/// The helper has other grants only.
#[tokio::test]
async fn without_the_grant_no_form_opens() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let path = format!("{FORM}?pool=tank&work=long");
    let (status, page) = text(&lab.router, &path, Some(&cookie)).await;
    assert_ne!(status, StatusCode::OK);
    assert!(page.contains("--schedules"), "{page}");
}

#[tokio::test]
async fn each_test_gets_its_own_time() {
    let site = Site::open().await;
    switch(&site, "pool=demo-backup&work=short&when=Sat+03:00").await;
    let (status, page) = review(&site, "pool=demo-backup&work=long&when=*-*-01+02:30").await;
    assert_eq!(status, StatusCode::OK);
    for part in [
        "Next runs of <code>*-*-01 02:30:00</code>",
        "Warning: the short test has the time Sat *-*-* 03:00:00, so a short test can begin while a long one runs.",
        "+ OnCalendar=*-*-01 02:30:00",
        "/etc/systemd/system/zino-selftest-long@ata\\x2dInvented_disk_EXAMPLE1004.timer.d/zino.conf",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    let (_, page) = apply(&site, &page).await;
    assert!(page.contains(DONE), "{page}");
    // The other way round, and only for the disks that have both.
    let (_, form) = site
        .get(&format!("{FORM}?pool=demo-backup&work=short"))
        .await;
    assert!(
        form.contains("the long test has the time *-*-01 02:30:00"),
        "{form}"
    );
    let (_, form) = site
        .get(&format!("{FORM}?pool=demo-media&work=short"))
        .await;
    assert!(!form.contains("can begin while"), "{form}");
    switch(&site, &format!("pool=demo-media&{ON}")).await;
    let (_, page) = site.get("/schedules").await;
    for part in ["*-*-01 02:30:00", "monthly, on 6 of 7 disks"] {
        assert!(page.contains(part), "{part}: {page}");
    }

    // The form starts with the time that the disks have.
    let (_, form) = site
        .get(&format!("{FORM}?pool=demo-backup&work=long"))
        .await;
    assert!(form.contains(r#"value="*-*-01 02:30:00""#), "{form}");
    assert!(form.contains("<td>on: *-*-01 02:30:00</td>"), "{form}");
    let (_, page) = review(&site, &format!("pool=demo-backup&{ON}")).await;
    for part in [
        "These disks get a new time: ",
        "- OnCalendar=*-*-01 02:30:00",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    assert!(!page.contains("systemctl enable"), "{page}");

    let [short, long] = [Short, Long].map(|test| {
        let timer = test.unit("ata-Invented_disk_EXAMPLE1004", "timer");
        site.nas.own_timer(&timer)
    });
    assert!(long.exists());
    switch(&site, &format!("pool=demo-backup&{OFF}")).await;
    assert!(!long.parent().unwrap().exists() && short.exists());
}

#[tokio::test]
async fn a_text_that_is_no_time_stays_in_the_form() {
    let site = Site::open().await;
    for (text, why) in [
        ("Sat+03:99", "systemd"),
        ("0+3+*+*+6", "cron"),
        ("cron", "Debian&#39;s cron job has no self-tests"),
        ("%25i", "only letters, digits"),
    ] {
        let body = format!("pool=demo-media&work=long&when={text}");
        let (status, page) = review(&site, &body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(page.contains(why), "{why}: {page}");
        let typed = text.replace('+', " ").replace("%25", "%");
        let typed = format!("value=\"{typed}\"");
        assert!(page.contains(&typed), "{typed}: {page}");
    }
    assert!(site.nas.ran().is_empty());

    // While someone types, only the runs come back. The other test counts with the time that it has.
    let runs = format!("{FORM}/runs");
    let (_, long) = site
        .post(&runs, "pool=demo-media&work=long&when=daily")
        .await;
    assert!(long.contains("less than two days apart") && !long.contains("can begin while"));
    assert!(!long.contains("<h1>"), "{long}");
    switch(&site, &format!("pool=demo-media&{ON}")).await;
    let body = "pool=demo-media&work=short&when=*-*-16+03:00";
    let (_, short) = site.post(&runs, body).await;
    assert!(
        short.contains("the long test has the time *-*-15 00:00:00"),
        "{short}"
    );
    // The same without scripts.
    let (_, page) = site.post(&format!("{FORM}/check"), body).await;
    assert!(page.contains("can begin while") && page.contains("*-*-16 03:00:00"));
}

#[tokio::test]
async fn files_of_others_for_a_timer_are_named() {
    let site = Site::open().await;
    switch(&site, &format!("pool=demo-backup&{SHORT}")).await;
    switch(&site, &format!("pool=demo-backup&{ON}")).await;
    let [short, long] =
        [Short, Long].map(|test| test.unit("ata-Invented_disk_EXAMPLE1004", "timer"));
    let own = site.nas.own_timer(&short);
    std::fs::create_dir(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "[Timer]\nOnCalendar=daily\n").unwrap();
    let file = "/etc/systemd/system/x.timer.d/mine.conf".to_owned();
    let theirs = (file.clone(), "Sat *-*-* 03:00:00".to_owned());
    site.nas
        .self_tests(|tests| tests.overrides.insert(long, theirs));
    let (_, form) = site
        .get(&format!("{FORM}?pool=demo-backup&work=short"))
        .await;
    assert!(form.contains("zino.conf was changed by hand"), "{form}");
    assert!(!form.contains(&file), "{form}");
    let (_, form) = site
        .get(&format!("{FORM}?pool=demo-backup&work=long"))
        .await;
    assert!(form.contains(&format!("runs at Sat *-*-* 03:00:00. {file} changes it.")));
    let body = "pool=demo-backup&work=short&when=Sat+04:00";
    let (status, page) = review(&site, body).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("was changed by hand"), "{page}");
}
