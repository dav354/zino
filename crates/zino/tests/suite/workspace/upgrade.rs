//! The upgrade of a pool of the invented NAS.

use super::Site;

const POOL: &str = "/pools/demo-media";

#[tokio::test]
async fn the_page_names_what_a_pool_lacks() {
    let site = Site::open().await;
    let (_, page) = site.get(POOL).await;
    for part in [
        "Not enabled, although the installed OpenZFS supports them: <code>fast_dedup</code>, <code>head_errlog</code>, <code>raidz_expansion</code>.",
        "<td>Support for advanced deduplication</td>",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    // Nothing recommends it.
    let (_, dashboard) = site.get("/").await;
    assert!(!dashboard.contains("pgrade"), "{dashboard}");
    // `compatibility=legacy` leaves out all of them.
    let (_, page) = site.get("/pools/demo-backup").await;
    assert!(!page.contains("data-lacks"));
}
