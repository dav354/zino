//! The upgrade of a pool of the invented NAS.

use axum::http::StatusCode;

use super::{Site, Trouble};
use crate::common::router::{plan_id, reason};
use zino_core::native::NativeText;
use zino_core::query::Query;

const POOL: &str = "/pools/demo-media";
const COMMAND: &str = "/usr/sbin/zpool upgrade demo-media";

async fn review(site: &Site) -> String {
    let (status, page) = site.post("/upgrade", "pool=demo-media").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page
}

async fn apply(site: &Site, review: &str, typed: &str) -> (StatusCode, String) {
    let body = format!("plan={}&confirm={typed}", plan_id(review));
    site.post("/upgrade/apply", &body).await
}

#[tokio::test]
async fn the_page_names_what_a_pool_lacks_and_the_menu_offers_the_upgrade() {
    let site = Site::open().await;
    let (_, page) = site.get(POOL).await;
    for part in [
        "Not enabled, although the installed OpenZFS supports them: <code>fast_dedup</code>, <code>head_errlog</code>, <code>raidz_expansion</code>.",
        r#"data-action="upgrade""#,
        "<td>Support for advanced deduplication</td>",
        "A feature cannot be turned off again",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    // Nothing recommends it.
    let (_, dashboard) = site.get("/").await;
    assert!(!dashboard.contains("pgrade"), "{dashboard}");
    // `compatibility=legacy` leaves out all of them.
    let (_, page) = site.get("/pools/demo-backup").await;
    assert!(!page.contains("data-lacks") && !page.contains(r#"data-action="upgrade""#));

    for feature in ["fast_dedup", "head_errlog", "raidz_expansion"] {
        site.nas.enable_feature(feature);
    }
    let (_, page) = site.post("/upgrade", "pool=demo-media").await;
    assert_eq!(reason(&page), "conflict");
    assert!(page.contains("already has every feature"), "{page}");
}

#[tokio::test]
async fn an_upgrade_needs_the_name_of_the_pool_and_enables_what_the_review_names() {
    let site = Site::open().await;
    let page = review(&site).await;
    for part in [
        "<h1>Review: Upgrade pool</h1>",
        "This enables 3 features of the installed OpenZFS.",
        "fast_dedup: Support for advanced deduplication (OpenZFS 2.3)",
        "head_errlog: Support for per-dataset on-disk error logs (OpenZFS 2.2, active at once)",
        "The pool then needs OpenZFS 2.3 or later. Earlier releases can no longer import it.",
        "This cannot be undone.",
        COMMAND,
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    assert!(!page.contains("starts from the pool"), "{page}");

    for typed in ["", "demo", "demo-media+"] {
        let (_, again) = apply(&site, &review(&site).await, typed).await;
        assert_eq!(reason(&again), "name_mismatch", "{typed:?}");
        assert!(again.contains(r#"name="plan""#), "a new review: {again}");
    }
    assert!(site.nas.ran().is_empty());

    let (status, done) = apply(&site, &page, "demo-media").await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done.contains("<h1>Done: Upgrade pool</h1>"), "{done}");
    assert!(done.contains("<h2>Enabled now</h2>") && done.contains("<li>fast_dedup</li>"));
    assert_eq!(site.nas.ran(), ["upgrade demo-media"]);
    let (_, page) = site.get(POOL).await;
    assert!(!page.contains("data-lacks") && !page.contains(r#"data-action="upgrade""#));
    let (_, gone) = site
        .post("/upgrade/apply", "plan=x&confirm=demo-media")
        .await;
    assert_eq!(reason(&gone), "plan_missing");
}

#[tokio::test]
async fn a_pool_that_the_host_starts_from_gets_the_strongest_warning() {
    let site = Site::open().await;
    site.nas.boots_from("demo-media/boot");
    let page = review(&site).await;
    let warning = "<strong>Warning:</strong> This host starts from the pool. Its boot loader may no longer read it";
    assert!(page.contains(warning), "{page}");
    // It is not refused.
    let (_, done) = apply(&site, &page, "demo-media").await;
    assert!(done.contains("Done: Upgrade pool"), "{done}");
}

#[tokio::test]
async fn a_feature_enabled_meanwhile_leads_to_a_new_review() {
    let site = Site::open().await;
    let page = review(&site).await;
    site.nas.enable_feature("head_errlog");
    let (_, again) = apply(&site, &page, "demo-media").await;
    assert_eq!(reason(&again), "changed");
    assert!(site.nas.ran().is_empty());
    assert!(again.contains("This enables 2 features") && !again.contains("head_errlog"));
    let (_, done) = apply(&site, &again, "demo-media").await;
    assert!(done.contains("Done: Upgrade pool"), "{done}");
}

#[tokio::test]
async fn an_upgrade_that_ends_early_lists_what_is_enabled() {
    let site = Site::open().await;
    for (enabled, shown) in [
        (0, "None of the features is enabled."),
        (1, "<li>head_errlog</li>"),
    ] {
        site.nas.trouble(Trouble {
            upgrade: Some(enabled),
            said: NativeText::read(b"cannot set property for 'demo-media'\n", false),
            ..Trouble::default()
        });
        let page = review(&site).await;
        let (_, failed) = apply(&site, &page, "demo-media").await;
        assert_eq!(reason(&failed), "command_failed");
        assert!(
            failed.contains("Not done: Upgrade pool") && failed.contains(shown),
            "{failed}"
        );
        assert!(!failed.contains("<li>fast_dedup</li>"), "{failed}");
        let quoted = "cannot set property for &#39;demo-media&#39;</pre>";
        assert!(failed.contains(quoted), "{failed}");
    }
}

#[tokio::test]
async fn a_suspended_pool_has_nothing_to_review() {
    let suspend = |site: &Site| {
        site.nas.trouble(Trouble {
            suspended: true,
            ..Trouble::default()
        });
    };
    let site = Site::open().await;
    suspend(&site);
    let (_, page) = site.get(POOL).await;
    let entry = r#"data-action="upgrade" data-available="false""#;
    assert!(page.contains(entry), "{page}");
    let hint = "Once its devices are back, run <code>zpool clear demo-media</code>.";
    assert!(page.contains(hint), "{page}");
    site.nas.trouble(Trouble::default());
    let before = review(&site).await;
    suspend(&site);
    let (_, again) = apply(&site, &before, "demo-media").await;
    let (_, refused) = site.post("/upgrade", "pool=demo-media").await;
    for page in [refused, again] {
        assert!(page.contains(hint), "{page}");
        assert!(!page.contains(r#"name="plan""#), "{page}");
    }
    assert!(site.nas.ran().is_empty());
    // `zpool clear` has brought it back.
    site.nas.trouble(Trouble::default());
    let (_, done) = apply(&site, &review(&site).await, "demo-media").await;
    assert!(done.contains("Done: Upgrade pool"), "{done}");
}

#[tokio::test]
async fn a_pool_without_a_grant_or_a_reading_is_not_reviewed() {
    let site = Site::open().await;
    let (_, page) = site.post("/upgrade", "pool=demo-backup").await;
    assert_eq!(reason(&page), "upgrade_not_granted");
    assert!(
        page.contains("<code>--pool-upgrade demo-backup</code>"),
        "{page}"
    );
    for pool in ["-a", "demo-media+-a", ""] {
        let (_, page) = site.post("/upgrade", &format!("pool={pool}")).await;
        assert_eq!(reason(&page), "invalid_pool", "{pool:?}");
    }
    site.nas.silence(Query::PoolFeatures);
    let (_, page) = site.post("/upgrade", "pool=demo-media").await;
    assert_eq!(reason(&page), "read_failed");
    assert!(site.nas.ran().is_empty());
}
