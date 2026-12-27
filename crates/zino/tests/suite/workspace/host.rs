//! The page of the host with the parameters of the ZFS module.

use axum::http::StatusCode;

use super::Site;
use crate::common::nas::Trouble;
use crate::common::router::plan_id;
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

impl Site {
    async fn wanted(&self, form: &str) -> (StatusCode, String) {
        self.post("/host/change", form).await
    }

    async fn applied(&self) -> (StatusCode, String) {
        let (status, review) = self.post("/host/review", "").await;
        assert_eq!(status, StatusCode::OK, "{review}");
        let plan = format!("plan={}", plan_id(&review));
        self.post("/host/apply", &plan).await
    }

    async fn waiting(&self) -> bool {
        let page = self.get("/").await.1;
        page.contains(r#"aria-label="Draft of parameters""#)
    }
}

#[tokio::test]
async fn a_value_runs_and_is_saved_after_its_review() {
    let site = Site::open().await;
    let (_, page) = site.get("/host").await;
    assert!(page.contains(r#"href="/host/change?name=zfs_txg_timeout""#));
    // One that nobody may change has no form.
    assert!(!page.contains("change?name=spa_config_path"));
    let (status, page) = site.get("/host/change?name=spa_config_path").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(page.contains("a file that the kernel writes as root"));

    let (status, form) = site.get("/host/change?name=zfs_txg_timeout").await;
    assert_eq!(status, StatusCode::OK);
    for part in [
        "keep it from starting",
        r#"value="10""#,
        "Running: 5. Saved: 10 in /etc/modprobe.d/zfs.conf.",
        "Max seconds worth of delta per txg",
    ] {
        assert!(form.contains(part), "{part}: {form}");
    }
    assert!(!form.contains(r#"name="reset""#));
    let (status, page) = site.wanted("name=zfs_txg_timeout&value=0x10").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(page.contains("without leading zeros") && page.contains(r#"value="0x10""#));

    let (_, page) = site.wanted("name=zfs_txg_timeout&value=+15+").await;
    assert!(page.contains("One change waits") && page.contains(r#"action="/host/review""#));
    let (_, page) = site
        .wanted("name=zio_taskq_read&value=fixed,1,4+null+scale+null")
        .await;
    assert!(page.contains("2 changes wait"));
    assert!(site.waiting().await);
    assert_eq!(site.nas.module().own(), None);

    let (_, review) = site.post("/host/review", "").await;
    for part in [
        "+ options zfs zfs_txg_timeout=15",
        "15 instead of 5, at once. It replaces the saved 10 from /etc/modprobe.d/zfs.conf.",
        "/etc/modprobe.d/zino.conf",
        "keep it from starting",
        "/sys/module/zfs/parameters/zfs_txg_timeout",
    ] {
        assert!(review.contains(part), "{part}: {review}");
    }
    assert_eq!(site.nas.module().running("zfs_txg_timeout"), "5");
    let (status, done) = site.applied().await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done.contains("The module took the values"));
    assert!(!site.waiting().await);
    assert_eq!(site.nas.module().running("zfs_txg_timeout"), "15");
    let own = site.nas.module().own().unwrap();
    assert!(
        own.ends_with("zio_taskq_read=\"fixed,1,4 null scale null\"\n"),
        "{own}"
    );
    let (_, page) = site.get("/host").await;
    let now = row(&page, "parameters", "zfs_txg_timeout");
    assert!(
        now.contains("zino.conf") && !now.contains("after a restart"),
        "{now}"
    );

    // Without Zino's line the other file counts again.
    let (_, form) = site.get("/host/change?name=zfs_txg_timeout").await;
    assert!(form.contains(r#"name="reset""#));
    site.wanted("name=zfs_txg_timeout&value=15&reset=on").await;
    let (_, review) = site.post("/host/review", "").await;
    let text = "15 stays until a restart. After that, 10 from /etc/modprobe.d/zfs.conf counts.";
    assert!(review.contains("- options zfs zfs_txg_timeout=15") && review.contains(text));
    let (status, _) = site.applied().await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(site.nas.module().running("zfs_txg_timeout"), "15");
}

#[tokio::test]
async fn a_refused_value_is_named_and_stays_in_the_draft() {
    let site = Site::open().await;
    site.wanted("name=zfs_txg_timeout&value=15").await;
    site.wanted("name=zio_taskq_read&value=nonsense").await;
    let (status, page) = site.applied().await;
    assert_eq!(status, StatusCode::CONFLICT, "{page}");
    assert!(page.contains("The former values are back"));
    assert!(page.contains("<li>zio_taskq_read=nonsense</li>"));
    assert_eq!(site.nas.module().running("zfs_txg_timeout"), "5");
    assert_eq!(site.nas.module().own(), None);
    assert!(site.waiting().await);
    let (status, _) = site.post("/host/discard", "").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert!(!site.waiting().await);
}

#[tokio::test]
async fn words_that_keep_zfs_from_loading_are_named_but_not_offered() {
    let site = Site::open().await;
    let (_, form) = site.get("/host/change?name=zfs_fletcher_4_impl").await;
    assert!(form.contains(r#"<option value="scalar">"#));
    assert!(!form.contains(r#"<option value="sse2">"#));
    assert!(form.contains("Not offered: superscalar, superscalar4, sse2, ssse3, avx2. Each works now, but keeps ZFS from loading at the next start."));
    let (status, page) = site.wanted("name=zfs_fletcher_4_impl&value=sse2").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(page.contains("sse2 works now, but keeps ZFS"));
    let untried = "Nobody has tried whether ZFS loads with";
    let (_, page) = site.wanted("name=zfs_fletcher_4_impl&value=scalar").await;
    assert!(page.contains("One change waits") && !page.contains(untried));

    // A text that no guest has loaded ZFS with.
    let (_, page) = site.wanted("name=zfs_vdev_scheduler&value=none").await;
    assert!(page.contains(untried));
    let (_, review) = site.post("/host/review", "").await;
    assert!(review.contains(&format!("{untried} zfs_vdev_scheduler=none")));
}

#[tokio::test]
async fn limits_of_the_arc_are_fields_with_a_unit() {
    let site = Site::open().await;
    let (_, form) = site.get("/host/arc").await;
    for part in ["% of memory. The host has 6.0 GiB", r#"value="512M""#] {
        assert!(form.contains(part), "{part}: {form}");
    }
    // Another file sets it, so an empty field could not take it away.
    let (status, page) = site.post("/host/arc", "max=&min=").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(page.contains("/etc/modprobe.d/zfs.conf sets zfs_arc_max"));
    // Saved, but not in use: saving it as shown is a change.
    let (_, page) = site.post("/host/arc", "max=512M&min=").await;
    assert!(page.contains("One change waits"), "{page}");
    // Whoever changes the other field leaves it alone.
    site.post("/host/discard", "").await;
    let (_, page) = site.post("/host/arc", "max=512M&min=0.25").await;
    assert!(page.contains("One change waits"), "{page}");
    let (_, page) = site.get("/host").await;
    assert_eq!(
        row(&page, "draft", "zfs_arc_min")
            .matches("268435456")
            .count(),
        1
    );
    site.post("/host/discard", "").await;
    let (status, _) = site.post("/host/arc", "max=1e3&min=").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Above the memory: ZFS ignores it, and it can still be saved.
    let (_, page) = site.post("/host/arc", "max=8&min=").await;
    let ignored = "ZFS ignores this zfs_arc_max while it runs";
    assert!(page.contains(ignored) && page.contains("(6.0 GiB)"));
    let later = "After a restart, 64 MiB count if no minimum is set.";
    assert!(!page.contains(later));
    let (_, page) = site.post("/host/arc", "max=0.0625&min=").await;
    assert!(page.contains(ignored) && page.contains(later), "{page}");
    let (_, page) = site.post("/host/arc", "max=4&min=3").await;
    assert!(page.contains("2 changes wait") && !page.contains("ignores"));
    let (_, review) = site.post("/host/review", "").await;
    assert!(!review.contains("keep it from starting"));
    let (status, done) = site.applied().await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done.contains("Maximum: 4.0 GiB") && done.contains("Minimum: 3.0 GiB"));
    // Both run and are saved.
    let (_, page) = site.post("/host/arc", "max=4G&min=3G").await;
    assert!(page.contains("These values would change nothing, so the draft is empty."));
    assert!(!page.contains("already has"));
}

#[tokio::test]
async fn a_limit_that_only_runs_can_be_saved_and_a_hexadecimal_one_is_shown() {
    let site = Site::open().await;
    for (name, at, bytes) in [("zfs_arc_max", 1, 256 << 20), ("zfs_arc_min", 0, 128 << 20)] {
        let mut module = site.nas.module();
        module.limits[at] = bytes;
        std::fs::write(module.parameter(name), format!("{bytes}\n")).unwrap();
    }
    for saved in ["0x10000000", "02000000000", "268435456"] {
        let lines = format!("options zfs zfs_arc_max={saved} zfs_txg_timeout=0x10\n");
        std::fs::write(site.nas.module().configuration("zz.conf"), lines).unwrap();
        let (_, form) = site.get("/host/arc").await;
        assert!(form.contains(r#"value="256M""#), "{saved}: {form}");
        assert!(form.contains(r#"value="128M""#), "{form}");
    }
    let (_, form) = site.get("/host/change?name=zfs_txg_timeout").await;
    assert!(form.contains(r#"value="16""#), "{form}");

    // The maximum counts already, and the minimum only until the next start.
    let (_, page) = site.post("/host/arc", "max=256M&min=128M").await;
    assert!(page.contains("One change waits"), "{page}");
    let (_, review) = site.post("/host/review", "").await;
    assert!(review.contains("as it runs already"), "{review}");
    let (status, done) = site.applied().await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done.contains("zfs_arc_min: 134217728 (128.0 MiB, 2.1 % of memory), now saved"));
    let own = site.nas.module().own().unwrap();
    assert!(own.ends_with("options zfs zfs_arc_min=134217728\n"));
}

#[tokio::test]
async fn one_change_leaves_the_draft_and_the_task_names_the_others() {
    let site = Site::open().await;
    site.wanted("name=zfs_txg_timeout&value=15").await;
    site.wanted("name=zfs_txg_history&value=50").await;
    let (_, page) = site.get("/host").await;
    let drafted = row(&page, "draft", "zfs_txg_history");
    assert!(drafted.contains("50") && drafted.contains(r#"action="/host/remove""#));
    let (status, _) = site.post("/host/remove", "name=zfs_txg_history").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (_, page) = site.get("/host").await;
    assert_eq!(
        row(&page, "draft", "zfs_txg_timeout").matches("15").count(),
        1
    );
    // A parameter that a new module lacks can leave it as well.
    let path = site.nas.module().parameter("zfs_txg_timeout");
    std::fs::remove_file(&path).unwrap();
    let (_, page) = site.get("/host").await;
    assert!(row(&page, "draft", "zfs_txg_timeout").contains("unknown"));
    site.post("/host/remove", "name=zfs_txg_timeout").await;
    assert!(!site.waiting().await);
    std::fs::write(path, "5\n").unwrap();

    let names = [
        "zfs_txg_timeout",
        "zfs_txg_history",
        "metaslab_aliquot",
        "zfs_scrub_after_expand",
    ];
    for name in names {
        let (_, page) = site.wanted(&format!("name={name}&value=1")).await;
        assert!(page.contains("draft"), "{page}");
    }
    let (status, done) = site.applied().await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done.contains("<li>zfs_txg_timeout: 5 → 1</li>"), "{done}");
    let (_, tasks) = site.get("/tasks").await;
    assert!(
        tasks.contains("zfs_txg_timeout: 5 → 1") || tasks.contains("1 more"),
        "{tasks}"
    );
}

#[tokio::test]
async fn enter_in_the_form_saves_and_does_not_reset() {
    let site = Site::open().await;
    site.wanted("name=zfs_txg_timeout&value=15").await;
    site.applied().await;
    let (_, form) = site.get("/host/change?name=zfs_txg_timeout").await;
    let form = form.split(r#"action="/host/change""#).nth(1).unwrap();
    // A browser presses the first submit button of the form.
    let first = form.split(r#"<button type="submit""#).nth(1).unwrap();
    assert!(first.contains("Save in the draft") && form.contains(r#"name="reset""#));
}

#[tokio::test]
async fn a_share_of_the_memory_is_saved_in_bytes() {
    let site = Site::open().await;
    let (_, form) = site.get("/host/arc").await;
    assert!(form.contains("For example 4G or 50%. Without a unit it counts as GiB."));
    for max in ["0%25", "0.001%25", "100.5%25", "-1%25", "half%25"] {
        let (status, page) = site.post("/host/arc", &format!("max={max}&min=")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{max}");
        assert!(page.contains("above 0 and at most 100"));
    }

    // The warning is about the bytes.
    let (_, page) = site.post("/host/arc", "max=1%25&min=").await;
    assert!(page.contains("ZFS ignores this zfs_arc_max"), "{page}");
    let (_, page) = site.post("/host/arc", "max=33.3+%25&min=1").await;
    assert!(page.contains("2 changes wait") && !page.contains("ignores"));
    // The draft shows what was typed, and an untouched field keeps its bytes.
    let (_, form) = site.get("/host/arc").await;
    assert!(
        form.contains(r#"value="33.3 %""#) && form.contains(r#"value="1G""#),
        "{form}"
    );
    let (_, page) = site.post("/host/arc", "max=33.3+%25&min=1G").await;
    assert!(page.contains("2 changes wait"));
    let (_, review) = site.post("/host/review", "").await;
    for part in [
        "zfs_arc_max: 2144337920 (2.0 GiB, 33.3 % of memory) instead of",
        "zfs_arc_min: 1073741824 (1.0 GiB, 16.7 % of memory) instead of",
    ] {
        assert!(review.contains(part), "{part}: {review}");
    }
    let (status, done) = site.applied().await;
    assert_eq!(status, StatusCode::OK, "{done}");
    // Once saved it is a size.
    let (_, form) = site.get("/host/arc").await;
    assert!(form.contains(r#"value="2045M""#), "{form}");
    let (_, page) = site.get("/host").await;
    // In use, and saved.
    assert_eq!(page.matches("33.3 % of memory").count(), 2, "{page}");
}

#[tokio::test]
async fn a_host_that_cannot_change_says_why() {
    let site = Site::open().await;
    site.wanted("name=zfs_txg_timeout&value=15").await;
    type Edit = fn(&Site);
    let edits: [(&str, Edit); 2] = [
        ("This host starts from ZFS", |site| {
            site.nas.module().mounts = Ok("rpool/ROOT/pve-1 / zfs rw 0 0\n".into());
        }),
        ("was changed by hand", |site| {
            let mut module = site.nas.module();
            module.mounts = Ok("/dev/sda1 / ext4 rw 0 0\n".into());
            std::fs::write(module.configuration("zino.conf"), "options zfs a=1\n").unwrap();
        }),
    ];
    for (why, edit) in edits {
        edit(&site);
        let (_, page) = site.get("/host").await;
        assert!(page.contains(why), "{why}");
        assert!(!page.contains("/host/change") && !page.contains("/host/arc"));
        assert!(page.contains("362 of 362"));
        for (status, page) in [
            site.get("/host/change?name=zfs_txg_timeout").await,
            site.get("/host/arc").await,
            site.wanted("name=zfs_txg_timeout&value=16").await,
            site.post("/host/review", "").await,
        ] {
            assert_eq!(status, StatusCode::CONFLICT);
            assert!(page.contains(why), "{page}");
        }
    }
    assert_eq!(site.nas.module().running("zfs_txg_timeout"), "5");
}

#[tokio::test]
async fn a_reviewed_plan_runs_only_on_the_reviewed_host() {
    let site = Site::open().await;
    site.wanted("name=zfs_txg_timeout&value=15").await;
    let (_, review) = site.post("/host/review", "").await;
    let plan = format!("plan={}", plan_id(&review));
    let path = site.nas.module().parameter("zfs_txg_timeout");
    std::fs::write(path, "7\n").unwrap();
    // A new review instead of the change.
    let (_, page) = site.post("/host/apply", &plan).await;
    assert!(page.contains("15 instead of 7") && page.contains("name=\"plan\""));
    assert_eq!(site.nas.module().running("zfs_txg_timeout"), "7");
    let (status, _) = site.post("/host/apply", &plan).await;
    assert_eq!(status, StatusCode::GONE, "a plan runs once");
}
