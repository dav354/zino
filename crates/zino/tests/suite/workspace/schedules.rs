//! What maintains the invented NAS by itself.

use std::time::{Duration, Instant};

use axum::http::{Method, StatusCode};

use super::{DIALOG, Site, htmx};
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

pub(super) fn one(page: &str, source: &str) -> String {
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

#[tokio::test]
async fn a_host_that_hangs_is_asked_once_and_delays_no_page() {
    let site = Site::open().await;
    let (_, page) = site.get("/schedules").await;
    one(&page, "usb-disk.timer");
    tokio::time::sleep(Duration::from_millis(2100)).await;
    site.nas.trouble(Trouble {
        slow: Some((Query::ScheduleTimes, Duration::from_secs(8))),
        ..Trouble::default()
    });
    let started = Instant::now();
    let pages = ["/schedules", "/pools/demo-backup", "/api/v1/schedules"];
    let [list, pool, api] = futures_util::future::join_all(pages.map(|path| site.get(path)))
        .await
        .try_into()
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(6));
    assert_eq!(site.nas.slow_asked(), 1);
    // The last reading stays, and every page says that it is one.
    one(&list.1, "usb-disk.timer");
    for page in [&list.1, &pool.1] {
        assert!(
            page.contains("Could not read the current schedules: pending."),
            "{page}"
        );
    }
    assert!(!pool.1.contains("data-lacking"));
    assert!(api.1.contains(r#""error":"pending""#), "{}", api.1);
}

/// Review `when` for the scrub or TRIM of a pool.
async fn review(site: &Site, work: &str, pool: &str, when: &str) -> (StatusCode, String) {
    let form = format!("pool={pool}&work={work}&when={when}");
    site.post("/schedules/timer", &form).await
}

async fn apply(site: &Site, page: &str) -> (StatusCode, String) {
    let plan = page.split(r#"name="plan" value=""#).nth(1).unwrap();
    let plan = plan.split('"').next().unwrap();
    site.post("/schedules/apply", &format!("plan={plan}")).await
}

#[tokio::test]
async fn the_review_names_every_step_and_the_first_run() {
    let site = Site::open().await;
    let (_, page) = review(&site, "scrub", "demo-media", "monthly").await;
    for part in [
        "/usr/bin/systemctl enable --now -- zfs-scrub-monthly@demo-media.timer\n/usr/sbin/zfs set -- org.debian:periodic-scrub=disable demo-media",
        "its first run starts within an hour",
        "leaves this pool alone",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    let (_, page) = review(&site, "scrub", "demo-media", "weekly").await;
    assert!(
        page.contains("goes on. It first runs on the next date."),
        "{page}"
    );
    // Someone else changes the pool meanwhile.
    site.nas
        .by_hand("set -- org.debian:periodic-scrub=disable demo-media");
    let (_, page) = apply(&site, &page).await;
    assert!(page.contains("changed after the preview"), "{page}");
    assert!(site.nas.ran().iter().all(|line| !line.contains("enable")));
    assert_eq!(apply(&site, &page).await.0, StatusCode::OK);
    let (_, page) = site.get("/schedules").await;
    one(&page, "zfs-scrub-weekly@demo-media.timer");
    assert!(rows(&page, "/etc/cron.d/zfsutils-linux").is_empty());
}

#[tokio::test]
async fn a_pool_without_a_disk_for_it_gets_no_trim() {
    let site = Site::open().await;
    let why = "No disk of this pool supports TRIM.";
    let (_, page) = review(&site, "trim", "demo-backup", "Sat 03:00").await;
    assert!(page.contains(why) && !page.contains("Apply"), "{page}");
    let (_, page) = review(&site, "scrub", "demo-backup", "Sat 03:00").await;
    assert!(!page.contains(why), "{page}");
}

#[tokio::test]
async fn a_failed_step_names_what_is_left() {
    let site = Site::open().await;
    let (_, page) = review(&site, "scrub", "demo-media", "monthly").await;
    site.fail("set -- org.debian");
    let (_, page) = apply(&site, &page).await;
    assert!(page.contains("Only a part of the change is done"), "{page}");
    assert!(
        page.contains("<li>/usr/sbin/zfs set -- org.debian:periodic-scrub=disable demo-media</li>")
    );
    // Both work on the pool until someone finishes it.
    let (_, page) = site.get("/schedules").await;
    one(&page, "zfs-scrub-monthly@demo-media.timer");
    one(&page, "/etc/cron.d/zfsutils-linux");
    let (_, form) = site
        .get("/schedules/timer?pool=demo-media&work=scrub")
        .await;
    assert!(form.contains("More than one schedule is on"), "{form}");
    // Nothing is chosen for the operator.
    let field = form.split(r#"name="when""#).nth(1).unwrap();
    assert!(field.trim_start().starts_with(r#"value="""#), "{field}");
}

/// The entry of the menu with this ID.
fn entry<'a>(page: &'a str, id: &str) -> &'a str {
    let at = page.find(&format!(r#"data-action="{id}""#)).unwrap();
    let start = page[..at].rfind(['<']).unwrap();
    let end = page[at..]
        .find("\n      <")
        .map_or(page.len(), |end| at + end);
    &page[start..end]
}

#[tokio::test]
async fn one_menu_offers_what_a_pool_can_have() {
    let site = Site::open().await;
    let (_, pool) = site.get("/pools/demo-media").await;
    assert!(entry(&pool, "add-scrub").contains("pool=demo-media&#38;work=scrub"));
    assert!(entry(&pool, "add-trim").contains("pool=demo-media&#38;work=trim"));
    let (_, pool) = site.get("/pools/demo-backup").await;
    let trim = entry(&pool, "add-trim");
    assert!(trim.contains(r#"data-available="false""#), "{trim}");
    assert!(
        trim.contains("No disk of this pool supports TRIM."),
        "{trim}"
    );

    // The page of all schedules asks for the pool first.
    let (_, page) = site.get("/schedules").await;
    assert!(entry(&page, "add-trim").contains(r#"href="/schedules/timer?work=trim""#));
    let (status, form) = site.get("/schedules/timer?work=trim").await;
    assert_eq!(status, StatusCode::OK);
    assert!(form.contains(r#"<option value="demo-media">demo-media</option>"#));
    assert!(
        form.contains("demo-backup: No disk of this pool supports TRIM.</option>"),
        "{form}"
    );
    let (_, form) = site.get("/schedules/timer?work=scrub").await;
    assert!(form.contains(r#"<option value="demo-backup">demo-backup</option>"#));
    // A kind that the pool has already opens with the present choice.
    let (_, form) = site
        .get("/schedules/timer?work=scrub&pool=demo-backup")
        .await;
    assert!(
        form.contains(r#"value="monthly""#) && form.contains("Next runs of"),
        "{form}"
    );
}

#[tokio::test]
async fn the_result_and_the_task_name_the_old_and_the_new_schedule() {
    let site = Site::open().await;
    for (when, way, after) in [
        (
            "Sat%2003:00",
            "from Debian&#39;s cron job to Sat 03:00",
            "shows the next run",
        ),
        ("off", "from Sat 03:00 to off", "no cron job of Debian"),
        (
            "cron",
            "from off to Debian&#39;s cron job",
            "Cron does not say",
        ),
    ] {
        let (_, page) = review(&site, "scrub", "demo-media", when).await;
        let (_, page) = apply(&site, &page).await;
        assert!(
            page.contains(&format!("The schedule went {way}.")),
            "{page}"
        );
        assert!(page.contains(after), "{when}: {page}");
        let (_, page) = site.get("/").await;
        let entry = format!("Change scrub schedule {way}");
        assert!(page.contains(&entry), "{page}");
    }
    site.fail("enable --now");
    let (_, page) = review(&site, "scrub", "demo-media", "weekly").await;
    let (_, page) = apply(&site, &page).await;
    let way = "The change was from Debian&#39;s cron job to weekly.";
    assert!(page.contains(way), "{page}");
}

#[tokio::test]
async fn a_pool_that_nothing_scrubs_gets_a_suggestion() {
    let site = Site::open().await;
    let field = async |work: &str, pool: &str| {
        let form = format!("/schedules/timer?work={work}&pool={pool}");
        let (_, page) = site.get(&form).await;
        let field = page.split(r#"name="when""#).nth(1).unwrap();
        let value = field.split('"').nth(1).unwrap().to_owned();
        (value, page.contains("The time below is a suggestion."))
    };
    let (_, page) = review(&site, "scrub", "demo-backup", "off").await;
    apply(&site, &page).await;
    let monthly = "*-*-01 02:30".to_owned();
    assert_eq!(field("scrub", "demo-backup").await, (monthly, true));
    // Neither TRIM nor a pool that something scrubs gets one.
    let cron = field("scrub", "demo-media").await;
    assert_eq!(cron, ("cron".into(), false));
    let (_, page) = review(&site, "trim", "demo-media", "off").await;
    apply(&site, &page).await;
    assert_eq!(field("trim", "demo-media").await, ("off".into(), false));
    // Nor one whose schedules could not all be read.
    tokio::time::sleep(Duration::from_millis(2100)).await;
    site.nas.silence(Query::ScheduleTimes);
    let unsure = field("scrub", "demo-backup").await;
    assert_eq!(unsure, ("off".into(), false));
}

#[tokio::test]
async fn a_new_pool_can_be_chosen_at_once() {
    let site = Site::open().await;
    site.get("/schedules").await;
    site.nas.plug_in_drives();
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let (uri, cookie) = ("/schedules/timer?work=scrub", Some(&site.cookie[..]));
    let dialog = htmx(&site.router, Method::GET, uri, cookie, DIALOG, "").await;
    assert!(
        dialog.body.contains(r#"<option value="rack">"#),
        "{}",
        dialog.body
    );
}

#[tokio::test]
async fn only_known_schedules_have_a_form_and_leftovers_can_go_off() {
    let site = Site::open().await;
    let (_, page) = site.get("/schedules").await;
    for (source, changes) in [
        ("zfs-trim-weekly@demo-media.timer", true),
        ("/etc/cron.d/zfsutils-linux", true),
        ("usb-disk.timer", false),
        ("/etc/smartd.conf", false),
    ] {
        let row = page.split(&format!(r#"data-schedule="{source}""#)).nth(1);
        let row = row.unwrap().split("</tr>").next().unwrap();
        assert_eq!(row.contains("/schedules/timer?pool="), changes, "{source}");
    }
    let (_, page) = review(&site, "scrub", "demo-backup", "off").await;
    assert!(
        page.contains("nothing scrubs this pool after that"),
        "{page}"
    );
    for (work, pool, when, status, text) in [
        (
            "scrub",
            "gone",
            "monthly",
            StatusCode::NOT_FOUND,
            "not imported",
        ),
        (
            "scrub",
            "my%20pool",
            "off",
            StatusCode::BAD_REQUEST,
            "cannot name this pool",
        ),
        (
            "scrub",
            "demo-backup",
            "0%203%20*%20*%206",
            StatusCode::BAD_REQUEST,
            "looks like a line for cron. systemd writes it as days, date and time, for example <code>Sat 03:00</code>",
        ),
        (
            "scrub",
            "demo-backup",
            "someday",
            StatusCode::BAD_REQUEST,
            "systemd does not understand this time",
        ),
        (
            "scrub",
            "demo-backup",
            "*-02-30%2003:00",
            StatusCode::BAD_REQUEST,
            "This time never comes.",
        ),
        (
            "scrub",
            "demo-backup",
            "daily%0AUnit=x",
            StatusCode::BAD_REQUEST,
            "has only letters, digits, spaces",
        ),
        (
            "scrub",
            "demo-backup",
            "monthly",
            StatusCode::CONFLICT,
            "already has this schedule",
        ),
    ] {
        let (found, page) = review(&site, work, pool, when).await;
        assert_eq!(found, status, "{page}");
        assert!(page.contains(text), "{text}: {page}");
    }
}

#[tokio::test]
async fn a_free_time_is_shown_with_its_runs_before_it_is_set() {
    let site = Site::open().await;
    let runs = async |when: &str| {
        let form = format!("pool=demo-backup&work=scrub&when={when}");
        site.post("/schedules/timer/runs", &form).await
    };
    let (status, part) = runs("Sat%2003:00").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!part.contains("<h1"), "{part}");
    assert!(part.contains("<code>Sat *-*-* 03:00:00</code>"), "{part}");
    assert_eq!(part.matches("03:00:00 UTC</li>").count(), 3, "{part}");
    assert!(!part.contains("Warning"));
    assert!(runs("daily").await.1.contains("less than two days apart"));
    assert!(runs("0%203%20*%20*%206").await.1.contains("line for cron"));

    // Without scripts a button shows the same in the whole form, with the text as typed.
    let form = "pool=demo-backup&work=scrub&when=Sat%2003:00";
    let (_, page) = site.post("/schedules/timer/check", form).await;
    assert!(page.contains(r#"value="Sat 03:00""#) && page.contains("03:00:00 UTC</li>"));

    let back = r#"data-close href="/schedules">Cancel"#;
    assert!(page.contains(back), "{page}");

    let (_, page) = review(&site, "scrub", "demo-backup", "Sat%2003:00").await;
    assert!(page.contains(back), "{page}");
    for part in [
        "03:00:00 UTC</li>",
        "/etc/systemd/system/zfs-scrub-monthly@demo-backup.timer.d/zino.conf",
        "+ OnCalendar=Sat *-*-* 03:00:00",
        "/usr/bin/systemctl daemon-reload</pre>",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    assert!(apply(&site, &page).await.1.contains("Done:"));
    let (_, page) = site.get("/schedules").await;
    let row = one(&page, "zfs-scrub-monthly@demo-backup.timer");
    assert!(row.contains("Sat *-*-* 03:00:00") && !row.contains("External"));
    // The form knows it by the text of its preset.
    let form = "/schedules/timer?work=scrub&pool=demo-backup";
    let (_, page) = site.get(form).await;
    assert!(
        page.contains(r#"<option value="Sat 03:00" selected>"#),
        "{page}"
    );

    let path = site.nas.own_timer("zfs-scrub-monthly@demo-backup.timer");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text + "# mine\n").unwrap();
    let (_, page) = site.get(form).await;
    assert!(page.contains("zino.conf was changed by hand"), "{page}");
    let (status, page) = review(&site, "scrub", "demo-backup", "Sun%2003:00").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        page.contains("Zino&#39;s file for this timer was changed by hand"),
        "{page}"
    );
}
