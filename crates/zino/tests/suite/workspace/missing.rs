//! Pools and disks that were here before, and warnings that somebody muted.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;

use super::{Site, attention, between};
use crate::common::helper::Scratch;
use crate::common::nas::{self, Nas};
use crate::common::router::{Pam, post, session, session_of, text};
use zino_core::query::Query;
use zino_system::accounts::Account;
use zino_web::session::{IDLE, LIFETIME};
use zino_web::web::{App, router};

/// Until the next page reads the host again.
async fn later() {
    tokio::time::sleep(Duration::from_millis(2100)).await;
}

fn gone(page: &str) -> Vec<&str> {
    let lines = page.split(r#"data-gone=""#).skip(1);
    lines.map(|line| line.split('"').next().unwrap()).collect()
}

/// How many errors and warnings the bar of the panel names on another page.
async fn counted(site: &Site) -> [usize; 2] {
    let (_, page) = site.get("/schedules").await;
    let bar = between(&page, r#"id="panel-attention""#, "</span").to_owned();
    ["error", "warning"].map(|kind| {
        let before = bar.split(&format!(" {kind}")).next().unwrap();
        let number = before.rsplit(['>', ' ']).next().unwrap();
        number.parse().unwrap_or(0)
    })
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[tokio::test]
async fn a_missing_pool_is_named_until_it_returns() {
    let site = Site::with(Nas::with_drives()).await;
    let (_, page) = site.get("/").await;
    assert_eq!(gone(&page), [""; 0]);
    let troubled = attention(&page).len();
    assert_eq!(counted(&site).await.iter().sum::<usize>(), troubled);
    site.nas.pull_out_drives();
    later().await;
    let (_, page) = site.get("/").await;
    assert_eq!(gone(&page), ["1003", "1004"]);
    // Each of them is an error on every page.
    let [errors, _] = counted(&site).await;
    assert_eq!(page.matches(r#"data-severity="error""#).count(), errors);
    let line = words(between(&page, r#"data-gone="1003""#, "</li>"));
    assert!(line.contains("ids is not imported</strong>"), "{line}");
    assert!(line.contains("Last seen <time"), "{line}");
    assert!(line.contains("<code>zpool import</code>"), "{line}");
    // The rest of the list is still there.
    assert!(attention(&page)[0].starts_with("demo-backup is DEGRADED"));

    // A list that cannot be read calls nothing missing.
    site.nas.silence(Query::PoolList);
    later().await;
    let (_, page) = site.get("/").await;
    assert_eq!(gone(&page), [""; 0]);
    assert!(page.contains("Showing the last reading") || page.contains("Could not read"));

    site.nas.trouble(nas::Trouble::default());
    site.nas.plug_in_drives();
    later().await;
    let (_, page) = site.get("/").await;
    assert_eq!(gone(&page), [""; 0]);
}

#[tokio::test]
async fn a_pool_may_come_and_go_or_be_forgotten() {
    let site = Site::with(Nas::with_drives()).await;
    site.get("/").await;
    site.nas.pull_out_drives();
    let (status, _) = site.post("/missing-pools", "guid=1003&verdict=away").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    site.post("/missing-pools", "guid=1004&verdict=forget")
        .await;
    later().await;
    let (_, page) = site.get("/").await;
    assert_eq!(gone(&page), [""; 0]);
    let listed = counted(&site).await.iter().sum::<usize>();
    assert_eq!(listed, attention(&page).len(), "neither counts");
    let line = between(&page, r#"data-away="1003""#, "</li>");
    assert!(words(line).contains("ids is not here now, last seen"));
    assert!(!page.contains(r#"data-away="1004""#));

    // Neither lasts longer than it should.
    site.nas.plug_in_drives();
    later().await;
    let (_, page) = site.get("/").await;
    assert!(!page.contains("data-away"));
    site.nas.pull_out_drives();
    later().await;
    let (_, page) = site.get("/").await;
    assert_eq!(gone(&page), ["1004"]);
    site.post("/missing-pools", "guid=1003&verdict=expected")
        .await;
    let (_, page) = site.get("/").await;
    assert_eq!(gone(&page), ["1003", "1004"]);

    for bad in [
        "guid=1003",
        "guid=x&verdict=away",
        "guid=1003&verdict=destroy",
    ] {
        let (status, _) = site.post("/missing-pools", bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn a_viewer_sees_a_missing_pool_and_cannot_silence_it() {
    let scratch = Scratch::new();
    let nas = Arc::new(Nas::with_lost_drives());
    let router = nas::open_service(nas, Pam, &scratch.0.join("nas"), 8080, |_| {}).await;
    let vera = session_of(&router, "vera").await;
    let form = "guid=1003&verdict=forget";
    let (status, _) = post(&router, "/missing-pools", Some(&vera), form, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, page) = text(&router, "/", Some(&vera)).await;
    assert_eq!(gone(&page), ["1003", "1004"]);
    assert!(!page.contains("/missing-pools"));
}

#[tokio::test]
async fn a_dead_disk_keeps_its_serial_number() {
    let site = Site::with(Nas::with_drives()).await;
    let name = "ata-WDC_WD40EFRX-68N32N0_WD-WCC7K1AB2CD3";
    let row = |page: &str| {
        let row = between(page, &format!(r#"<tr data-vdev="{name}">"#), "</tr>");
        words(row)
    };
    let (_, page) = site.get("/pools/ids").await;
    assert!(!row(&page).contains("data-remembered"));
    site.nas.kill_disk(true);
    later().await;
    let (_, page) = site.get("/pools/ids").await;
    let dead = row(&page);
    assert!(dead.contains("UNAVAIL") && dead.contains("data-remembered"));
    assert!(
        dead.contains(r#"<span class="muted">WD-WCC7K1AB2CD3</span>"#),
        "{dead}"
    );
    assert!(dead.contains("16.4 TiB"), "{dead}");
    let (_, page) = site.get("/pools/ids/disks/3100").await;
    assert!(page.contains("serial number WD-WCC7K1AB2CD3"));
    assert!(words(&page).contains("The disk does not answer. This is what it said on <time"));

    // One that was dead from the start never said anything.
    let (_, page) = site.get("/pools/ids/disks/3101").await;
    let line = words(between(&page, "data-nameless>", "</p>"));
    assert!(line.contains("The serial number is not known."), "{line}");
    assert!(line.contains("WCC7K4EF5GH6-part1</code>"), "{line}");
}

/// The key of the warning with this title, as a form sends it.
fn key(page: &str, title: &str) -> String {
    let line = page.split("<li").find(|line| {
        let start = line.split("</strong>").next().unwrap();
        start.contains(title)
    });
    let line = line.unwrap_or_else(|| panic!("no warning {title}"));
    let key = between(line, r#"name="key" value=""#, "\"");
    let bytes = key.bytes().map(|byte| format!("%{byte:02X}"));
    bytes.collect()
}

#[tokio::test]
async fn a_muted_warning_stays_reachable_and_hides_nothing_worse() {
    let site = Site::with(Nas::with_drives()).await;
    let (_, page) = site.get("/").await;
    let warns = |page: &str| {
        let shown = attention(page);
        shown.iter().any(|line| line.starts_with("ids is"))
    };
    assert!(warns(&page));
    let [errors, warnings] = counted(&site).await;
    let degraded = key(&page, "ids is DEGRADED");
    let form = format!("key={degraded}&days=7&reason=new+disk+<ordered>");
    let (status, _) = site.post("/warnings/mute", &form).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (_, page) = site.get("/").await;
    assert!(!warns(&page) && attention(&page).len() > 1);
    assert_eq!(counted(&site).await, [errors - 1, warnings]);
    assert!(words(&page).contains("1 muted warning </summary>"));
    let muted = words(between(&page, "data-muted>", "</li>"));
    assert!(muted.contains("ids is DEGRADED") && muted.contains("by alice: new disk"));
    assert!(!muted.contains("<ordered>"), "{muted}");
    // The pool itself never looks healthy.
    assert!(between(&page, r#"data-pool="ids""#, "</tr>").contains("DEGRADED"));

    // One more disk fails, so the pool is degraded for another reason.
    site.nas.kill_disk(true);
    later().await;
    let (_, page) = site.get("/").await;
    assert!(warns(&page));
    assert!(!page.contains("data-muted"));

    site.nas.kill_disk(false);
    later().await;
    let (_, page) = site.get("/").await;
    assert!(page.contains("data-muted"), "the time is not up");
    site.post("/warnings/unmute", &format!("key={degraded}"))
        .await;
    let (_, page) = site.get("/").await;
    assert!(warns(&page) && !page.contains("data-muted"));

    let long = "x".repeat(201);
    for bad in [
        format!("key={degraded}&days=365&reason="),
        format!("key={degraded}&days=7&reason={long}"),
        format!("key={degraded}&days=7&reason=a%0Ab"),
        "key=&days=7&reason=".into(),
        "days=7&reason=".into(),
    ] {
        let (status, _) = site.post("/warnings/mute", &bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn a_disk_with_a_new_finding_warns_again() {
    let site = Site::open().await;
    let disk = "/pools/demo-media/disks/3001";
    site.get(disk).await;
    let (_, page) = site.get("/").await;
    let title = "sda in demo-media has SMART findings";
    let form = format!("key={}&days=90&reason=", key(&page, title));
    site.post("/warnings/mute", &form).await;
    let warns = async || {
        site.get(disk).await;
        let (_, page) = site.get("/").await;
        attention(&page).iter().any(|line| line.starts_with(title))
    };
    assert!(!warns().await);
    let node = "/dev/sda1".to_owned();
    site.nas.self_tests(|tests| tests.bad_logs.insert(node));
    assert!(warns().await);
}

/// `serve` on this NAS as the service that keeps `file`.
async fn service(nas: &Arc<Nas>, file: &Path) -> (Arc<App<Arc<Nas>, Pam>>, axum::Router, String) {
    let (uid, _) = zino_system::host::ids();
    let account = Account {
        uid,
        name: "alice".into(),
    };
    let app = App::with_reader(nas.clone(), Pam, account, 8080, IDLE, LIFETIME, nas.clone());
    app.recall(file.to_owned());
    let router = router(app.clone());
    let cookie = session(&router).await;
    (app, router, cookie)
}

#[tokio::test]
async fn a_restart_remembers_pools_that_no_page_showed() {
    let scratch = Scratch::new();
    let file = scratch.0.join("seen.json");
    let nas = Arc::new(Nas::with_drives());
    let (app, ..) = service(&nas, &file).await;
    let looking = tokio::spawn(app.remember());
    while !file.exists() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    looking.abort();

    nas.pull_out_drives();
    let (_, router, cookie) = service(&nas, &file).await;
    let (_, page) = text(&router, "/", Some(&cookie)).await;
    assert_eq!(gone(&page), ["1003", "1004"]);
    // The verdict is on the disk before the answer.
    let form = "guid=1003&verdict=away";
    post(&router, "/missing-pools", Some(&cookie), form, None).await;
    let (_, router, cookie) = service(&nas, &file).await;
    let (_, page) = text(&router, "/", Some(&cookie)).await;
    assert_eq!(gone(&page), ["1004"]);

    // A damaged file costs the memory and nothing else, and the next one replaces it.
    std::fs::write(&file, "{").unwrap();
    let (app, router, cookie) = service(&nas, &file).await;
    let (status, page) = text(&router, "/", Some(&cookie)).await;
    assert_eq!((status, gone(&page)), (StatusCode::OK, vec![]));
    app.keep().await;
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("demo-media")
    );
}
