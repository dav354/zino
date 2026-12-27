//! The page of the host with the parameters of the ZFS module.

use axum::http::StatusCode;

use super::Site;
use crate::common::nas::Trouble;
use zino_core::query::Query;

fn row(page: &str, section: &str, name: &str) -> String {
    let table = page
        .split(&format!(r#"data-section="{section}""#))
        .nth(1)
        .unwrap();
    let row = table
        .split(&format!(r#"data-parameter="{name}""#))
        .nth(1)
        .unwrap();
    row.split("</tr>").next().unwrap().replace("<wbr />", "")
}

#[tokio::test]
async fn the_host_lists_every_parameter_and_what_sets_it() {
    let site = Site::open().await;
    let (status, page) = site.get("/host").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("362 of 362"));
    let limit = row(&page, "arc", "zfs_arc_max");
    for part in [
        "2.8 GiB",
        "512.0 MiB",
        "after a restart",
        "/etc/modprobe.d/zfs.conf",
    ] {
        assert!(limit.contains(part), "{part}: {limit}");
    }
    assert!(!limit.contains("ignored by ZFS"));
    // What someone saved comes first, the rest follows by name.
    let names: Vec<_> = page
        .split(r#"data-section="parameters""#)
        .nth(1)
        .unwrap()
        .split(r#"data-parameter=""#)
        .skip(1)
        .map(|row| row.split('"').next().unwrap())
        .collect();
    assert_eq!(names[..2], ["zfs_arc_max", "zfs_prefetch_disable"]);
    assert!(names[..5].is_sorted() && names[5..].is_sorted());
    assert_eq!(names[5], "brt_zap_default_bs");
    let selection = row(&page, "parameters", "zfs_vdev_raidz_impl");
    assert!(selection.contains("fastest") && !selection.contains('['));
    let fixed = row(&page, "parameters", "spa_config_path");
    assert!(fixed.contains("after a restart"), "{fixed}");
    assert!(!page.contains("role=\"alert\""));
}

#[tokio::test]
async fn the_search_works_without_scripts() {
    let site = Site::open().await;
    for (search, count) in [
        ("arc+MAX", None),
        ("zfs-most.conf", Some(2)),
        ("nothing%3C", Some(0)),
    ] {
        let (_, page) = site.get(&format!("/host?search={search}")).await;
        let table = page.split(r#"data-section="parameters""#).nth(1).unwrap();
        let found = table.matches(r#"data-found="true""#).count();
        assert!(page.contains(&format!("{found} of 362")), "{search}");
        assert!(
            count.is_none_or(|count| count == found),
            "{search}: {found}"
        );
        assert!(!page.contains("nothing<"));
    }
}

#[tokio::test]
async fn an_unknown_saved_value_is_not_an_empty_one() {
    let site = Site::open().await;
    site.nas.trouble(Trouble {
        silent: vec![Query::ParameterOptions, Query::ParameterMeanings],
        ..Trouble::default()
    });
    let (status, page) = site.get("/host").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Could not read the saved values"));
    assert!(page.contains("Could not read the meaning of the parameters"));
    assert!(page.contains("362 of 362"));
}
