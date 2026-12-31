//! Shares on the invented NAS: what the pages list, and changes from the draft to Apply.

use axum::http::StatusCode;

use super::{Site, between, lab};
use crate::common::nas::Trouble;
use crate::common::router::{plan_id, reason, session, text};
use zino_core::query::Query;
use zino_core::share::{EXPORTS, OWN_EXPORTS};

const PHOTOS: &str = "dataset=demo-media/photos";
const PATH: &str = "/srv/media/photos";
const HEADER: &str = "# Written by Zino. It does not touch this file after a change by hand.\n";
const OPTIONS: &str = "sync,root_squash,sec=sys,no_subtree_check,mountpoint";

#[tokio::test]
async fn shares_name_their_origin_access_and_state() {
    let site = Site::open().await;
    let (status, page) = site.get("/shares").await;
    assert_eq!(status, StatusCode::OK);
    let rows: Vec<_> = ["SMB", "NFS"]
        .iter()
        .flat_map(|kind| {
            let table = page
                .split(&format!(r#"data-section="shares{kind}""#))
                .nth(1);
            let table = table.unwrap().split("</table>").next().unwrap();
            table.split("<tr>").skip(2).map(cells).collect::<Vec<_>>()
        })
        .collect();
    let row = |path: &str| rows.iter().find(|row| row[0] == path).unwrap();
    for (path, rest) in [
        (
            "/srv/media/exchange",
            "demo-media/exchange|10.20.0.0/24 (write)|exportfs|Active until a restart",
        ),
        (
            "/srv/media/library/films",
            "demo-media/library/films|10.20.0.0/24 (read)|/etc/exports|Active",
        ),
        (
            "/srv/media/library/music",
            "music|demo-media/library/music|guests (read), all SMB accounts (read)|smb.conf|Active",
        ),
        (
            "/srv/media/library/series",
            "demo-media/library/series|10.20.0.0/24 (read)|sharenfs|Active",
        ),
        (
            "/srv/media/photos",
            "photos|demo-media/photos|alex (write), kim (read)|smb.conf|Active",
        ),
        (
            "/srv/media/private",
            "private|demo-media/private|kim (write)|smb.conf|Not mounted, directory exposed",
        ),
        (
            "/srv/media/projects",
            "demo-media/projects|10.20.0.15 (write)|/etc/exports|Not active",
        ),
    ] {
        // The last cell has the buttons.
        let row = row(path);
        assert_eq!(row[1..row.len() - 1].join("|"), rest, "{path}");
    }
    assert_eq!(rows.len(), 7);
    // What needs attention comes first.
    let problem = page
        .find("demo-media/private is shared but not mounted")
        .unwrap();
    assert!(problem < page.find("<table").unwrap());
    assert_eq!(page.matches("data-problem").count(), 1);
    assert!(page.contains(r#"href="/shares" aria-current="page""#));
}

/// The text of every cell of a table row.
pub(super) fn cells(row: &str) -> Vec<String> {
    let cells = row.split("<td").skip(1).map(|cell| {
        let cell = cell.split_once('>').unwrap().1;
        let cell = cell.split("</td>").next().unwrap();
        // The addresses have a test of their own.
        let cell = cell.split(r#"<code class="address""#).next().unwrap();
        let text = cell.split('<').map(|part| part.rsplit('>').next().unwrap());
        text.collect::<String>().trim().to_owned()
    });
    cells.collect()
}

#[tokio::test]
async fn a_dataset_shows_its_own_shares_only() {
    let site = Site::open().await;
    let (_, page) = site.get("/datasets/demo-media/photos?tab=sharing").await;
    assert_eq!(page.matches("<td>SMB</td>").count(), 1);
    assert!(!page.contains("<th>Dataset</th>") && !page.contains("<td>NFS</td>"));
    let (_, page) = site.get("/datasets/demo-media/vault?tab=sharing").await;
    assert!(page.contains("This dataset is not shared."));
    // A volume has no files to share.
    let (status, page) = site.get("/datasets/demo-media/vm?tab=sharing").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!page.contains("id=\"tab:Sharing\""));
}

#[tokio::test]
async fn a_failed_source_hides_no_other_shares() {
    let site = Site::open().await;
    site.nas.silence(Query::Samba);
    let (status, page) = site.get("/shares").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Could not read the Samba configuration"));
    assert!(page.contains("sharesNFS") && !page.contains("sharesSMB"));
}

#[tokio::test]
async fn a_host_without_file_servers_never_mentions_shares() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let (_, page) = text(&lab.router, "/datasets/tank/media", Some(&cookie)).await;
    assert!(!page.contains("/shares") && !page.contains("Sharing"));
    for path in ["/shares", "/datasets/tank/media?tab=sharing"] {
        let (status, _) = text(&lab.router, path, Some(&cookie)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}

impl Site {
    /// Zino's file, and what the server offers.
    fn exported(&self) -> (Option<String>, String) {
        self.nas
            .exports(|server| (server.own().map(str::to_owned), server.active().to_owned()))
    }

    pub(super) async fn save(&self, form: &str) -> String {
        let (status, page) = self.post("/shares/export", form).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains("Saved in the draft"), "{page}");
        page
    }

    pub(super) async fn review(&self) -> String {
        let (status, page) = self.post("/shares/review", "").await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page
    }

    pub(super) async fn apply(&self, review: &str) -> (StatusCode, String) {
        let plan = format!("plan={}", plan_id(review));
        self.post("/shares/apply", &plan).await
    }

    /// Whether every page still asks to review the draft.
    pub(super) async fn drafts(&self) -> bool {
        self.get("/")
            .await
            .1
            .contains(r#"aria-label="Draft of shares""#)
    }
}

/// The removed and added lines of a review.
pub(super) fn difference(page: &str) -> Vec<&str> {
    let lines = page.split("<pre data-difference>").nth(1).unwrap();
    lines
        .split("</pre>")
        .next()
        .unwrap()
        .trim()
        .lines()
        .collect()
}

#[tokio::test]
async fn an_export_waits_in_the_draft_until_it_is_applied() {
    let site = Site::open().await;
    let before = site.exported();
    let (status, form) = site.get(&format!("/shares/export?{PHOTOS}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(form.contains(
        "clients see demo-media/photos/2024, demo-media/photos/2025, demo-media/photos/raw as empty"
    ));

    let saved = site
        .save(&format!(
            "{PHOTOS}&write=10.20.0.15%0A10.20.0.16&read=10.20.0.0/24"
        ))
        .await;
    assert!(saved.contains("One change waits") && saved.contains(r#"id="review-draft""#));
    assert_eq!(site.exported(), before);
    assert!(site.drafts().await);
    // The form continues from the draft.
    let (_, form) = site.get(&format!("/shares/export?{PHOTOS}")).await;
    assert!(form.contains("10.20.0.15\n10.20.0.16"));

    let review = site.review().await;
    let line = format!(
        "{PATH} 10.20.0.15(rw,{OPTIONS}) 10.20.0.16(rw,{OPTIONS}) 10.20.0.0/24(ro,{OPTIONS})"
    );
    assert_eq!(difference(&review), [format!("+ {line}")]);
    assert!(review.contains(OWN_EXPORTS) && review.contains("exportfs -ra"));
    for part in [
        r#"action="/shares/apply""#,
        r#"data-close href="/shares""#,
        "<h2>Effect</h2>",
    ] {
        assert!(review.contains(part), "{part}");
    }
    // Loading the files has consequences beyond the draft.
    assert!(review.contains("Also becomes active: /srv/media/projects"));
    assert!(review.contains("Ends, because no file defines it: /srv/media/exchange"));
    assert!(review.contains("see empty directories instead of demo-media/photos/2024"));
    assert_eq!(site.exported(), before);

    let (status, done) = site.apply(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let (own, active) = site.exported();
    assert_eq!(own, Some(format!("{HEADER}{line}\n")));
    assert!(active.contains("/srv/media/photos\t10.20.0.15(rw"));
    assert!(!site.drafts().await);
    let (_, page) = site.get("/datasets/demo-media/photos?tab=sharing").await;
    assert!(page.contains("<td>Zino</td>") && page.contains(r#"value="/srv/media/photos""#));
    let (_, page) = site.get("/").await;
    assert!(page.contains("Change NFS exports"));
}

#[tokio::test]
async fn a_changed_and_a_removed_export_show_the_former_line() {
    let site = Site::open().await;
    site.save(&format!("{PHOTOS}&read=*")).await;
    let review = site.review().await;
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);

    // Back to what is saved: nothing is left to review.
    site.save(&format!("{PHOTOS}&write=*")).await;
    assert!(site.drafts().await);
    let saved = site.save(&format!("{PHOTOS}&read=*")).await;
    assert!(saved.contains("so the draft is empty") && !saved.contains("review-draft"));
    assert!(!site.drafts().await);

    site.save(&format!("{PHOTOS}&write=*&descendants=on")).await;
    let review = site.review().await;
    let changed = difference(&review);
    assert_eq!(changed[0], format!("- {PATH} *(ro,{OPTIONS})"));
    assert!(changed[1].starts_with("+ ") && changed[1].contains("crossmnt"));
    assert!(!review.contains("empty directories instead"));

    let (status, page) = site.post("/shares/remove", &format!("path={PATH}")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let review = site.review().await;
    assert_eq!(difference(&review), [format!("- {PATH} *(ro,{OPTIONS})")]);
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    let (own, active) = site.exported();
    assert!(own.is_none_or(|own| !own.contains(PATH)) && !active.contains(PATH));
}

/// The value that a choice of the form stands on.
fn chosen<'a>(page: &'a str, name: &str) -> &'a str {
    let field = between(page, &format!("name=\"{name}\""), "</select>");
    let before = field.split(" selected").next().unwrap();
    let value = before.rsplit("value=\"").next().unwrap();
    value.split('"').next().unwrap()
}

#[tokio::test]
async fn programs_of_clients_work_here_only_on_request() {
    let site = Site::open().await;
    let form = async || {
        let (_, page) = site.get(&format!("/shares/export?{PHOTOS}")).await;
        chosen(&page, "programs") == "on"
    };
    let command = |value| {
        let set = format!("zfs set -- setuid={value} devices={value} demo-media/photos");
        move |page: &str| page.contains(&set)
    };
    let (off, on) = (command("off"), command("on"));
    let risk = "Clients can leave programs that run on this host";
    let first = "setuid and devices change first.";

    // Nothing is exported yet, so the host's defaults are no choice of anyone.
    assert!(!form().await);
    site.save(&format!("{PHOTOS}&write=10.20.0.15")).await;
    let review = site.review().await;
    assert!(off(&review) && review.contains(first), "{review}");
    assert!(!review.contains(risk));
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    let ran = site.nas.ran();
    assert!(off(&format!("zfs {}", ran.last().unwrap())), "{ran:?}");
    assert!(!form().await);

    // The same export again, but with programs: only the filesystem changes.
    let open = format!("{PHOTOS}&write=10.20.0.15&programs=on");
    site.save(&open).await;
    assert!(form().await);
    let review = site.review().await;
    assert!(on(&review) && review.contains(risk), "{review}");
    assert!(!review.contains("data-difference"));
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    assert!(form().await);
    assert!(site.save(&open).await.contains("so the draft is empty"));

    // A change of the export itself warns again and leaves the filesystem alone.
    site.save(&format!("{open}&read=*")).await;
    let review = site.review().await;
    assert!(!on(&review) && !off(&review) && review.contains(risk));
    assert!(!review.contains(first));

    // Who may only read leaves nothing behind.
    site.save(&format!("{PHOTOS}&read=*&programs=on")).await;
    let review = site.review().await;
    assert!(!on(&review) && !off(&review) && !review.contains(risk));
}

#[tokio::test]
async fn a_filesystem_that_keeps_its_programs_is_not_exported() {
    let site = Site::open().await;
    let before = site.exported();
    site.nas.trouble(Trouble {
        commands: vec!["set -- setuid=off".into()],
        ..Trouble::default()
    });
    site.save(&format!("{PHOTOS}&write=*")).await;
    let review = site.review().await;
    let (status, page) = site.apply(&review).await;
    assert_ne!(status, StatusCode::OK);
    assert_eq!(reason(&page), "command_failed");
    assert!(page.contains("no share changed"), "{page}");
    assert_eq!(site.exported(), before);
    assert!(site.drafts().await);
}

#[tokio::test]
async fn a_share_names_its_addresses_and_can_be_added_from_the_page_of_all() {
    let site = Site::open().await;
    let (_, page) = site.get("/shares").await;
    let page = page.replace("<wbr />", "");
    let host = between(&page, r#"<span class="host">"#, "</span>");
    let address = |at: String| {
        let found = page.split(r#"<code class="address""#).any(|part| {
            let text = part.split('>').nth(1).unwrap_or_default();
            text.split('<').next().unwrap().trim() == at
        });
        assert!(found, "{at}: {page}");
    };
    address(format!(r"\\{host}\photos"));
    address(format!("smb://{host}/photos"));
    address(format!("{host}:/srv/media/library/films"));
    assert!(page.contains(r#"href="/shares/add""#));
    let (status, form) = site.get("/shares/add").await;
    assert_eq!(status, StatusCode::OK);
    let downloads = r#"<option value="demo-media/downloads">"#;
    assert!(form.contains(downloads) && form.contains(r#"formaction="/shares/export""#));
    // Nobody can share what is not mounted.
    assert!(!form.contains(r#"value="demo-media/private""#), "{form}");
}

#[tokio::test]
async fn one_change_leaves_the_draft_and_the_others_stay() {
    let site = Site::open().await;
    site.save(&format!("{PHOTOS}&read=*")).await;
    site.save("dataset=demo-media/downloads&read=*").await;
    let review = site.review().await;
    assert!(
        review.contains("Add NFS export /srv/media/downloads"),
        "{review}"
    );
    let (status, rest) = site
        .post("/shares/forget", "kind=nfs&name=/srv/media/downloads")
        .await;
    assert_eq!(status, StatusCode::OK, "{rest}");
    assert!(rest.contains("Review shares") && !rest.contains("/srv/media/downloads"));
    let (_, done) = site.apply(&rest).await;
    assert!(
        done.contains("NFS export /srv/media/photos added."),
        "{done}"
    );
    // The list of tasks says for which share.
    let (_, page) = site.get("/").await;
    let tasks = page.split("data-tasks").nth(1).unwrap();
    assert!(tasks.contains("/srv/media/photos"), "{tasks}");
}

#[tokio::test]
async fn a_destroyed_dataset_does_not_block_the_draft() {
    let site = Site::open().await;
    site.save("dataset=demo-media/downloads&read=*").await;
    site.save(&format!("{PHOTOS}&read=*")).await;
    assert!(site.nas.by_hand("destroy -- demo-media/downloads"));
    let review = site.review().await;
    assert!(
        review.contains(
            "The dataset of NFS export /srv/media/downloads is gone, so the draft no longer has it."
        ),
        "{review}"
    );
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    assert!(!site.drafts().await);
}

#[tokio::test]
async fn a_draft_is_discarded_only_after_a_question_that_names_its_people() {
    let site = Site::open().await;
    site.save(&format!("{PHOTOS}&read=*")).await;
    let (_, page) = site.get("/shares").await;
    assert!(page.contains(r#"href="/shares/discard""#));
    assert!(!page.contains(r#"action="/shares/discard""#));
    let (status, question) = site.get("/shares/discard").await;
    assert_eq!(status, StatusCode::OK);
    let person = between(
        &page,
        r#"<details class="menu" id="user-menu">"#,
        "</summary>",
    );
    let person = person.split('>').nth(1).unwrap();
    assert!(
        question.contains(&format!("So far {person} worked on it.")),
        "{question}"
    );
    assert!(question.contains("Add NFS export /srv/media/photos"));
    assert!(question.contains(r#"action="/shares/discard""#) && site.drafts().await);
}

#[tokio::test]
async fn a_discarded_draft_never_reaches_the_host() {
    let site = Site::open().await;
    let before = site.exported();
    site.save(&format!("{PHOTOS}&read=*")).await;
    let review = site.review().await;
    let (status, _) = site.post("/shares/discard", "").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert!(!site.drafts().await);
    let (status, page) = site.apply(&review).await;
    assert_ne!(status, StatusCode::OK, "{page}");
    assert_eq!(reason(&page), "plan_missing");
    assert_eq!(site.exported(), before);
}

#[tokio::test]
async fn a_file_that_changed_meanwhile_leads_to_a_new_review() {
    let site = Site::open().await;
    site.save(&format!("{PHOTOS}&read=*")).await;
    let review = site.review().await;
    site.nas.exports(|server| {
        let files = server.files.exports.as_mut().unwrap();
        let by_hand = files.iter_mut().find(|(path, _)| path == EXPORTS).unwrap();
        by_hand.1 += "/srv/media/downloads 10.20.0.9(ro)\n";
    });
    let (_, again) = site.apply(&review).await;
    assert_eq!(reason(&again), "changed");
    assert!(
        again.contains("Also becomes active: /srv/media/downloads"),
        "{again}"
    );
    assert!(site.exported().0.is_none() && site.drafts().await);
    // Same path and client, but the pending export now permits writes.
    site.nas.exports(|server| {
        let files = server.files.exports.as_mut().unwrap();
        let by_hand = files.iter_mut().find(|(path, _)| path == EXPORTS).unwrap();
        by_hand.1 = by_hand.1.replace("10.20.0.9(ro)", "10.20.0.9(rw)");
    });
    let (_, changed) = site.apply(&again).await;
    assert_eq!(reason(&changed), "changed");
    assert!(changed.contains("/srv/media/downloads for 10.20.0.9 (rw)"));
    assert!(site.exported().0.is_none() && site.drafts().await);
    let (status, page) = site.apply(&changed).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(
        site.exported()
            .1
            .contains("/srv/media/downloads\t10.20.0.9(rw")
    );
}

#[tokio::test]
async fn an_exported_filesystem_is_not_destroyed() {
    let site = Site::open().await;
    let destroy = "action=destroy_dataset&name=demo-media/downloads";
    let (status, _) = site.post("/changes/destructive", destroy).await;
    assert_eq!(status, StatusCode::OK);

    site.save("dataset=demo-media/downloads&read=*").await;
    let review = site.review().await;
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    let (status, page) = site.post("/changes/destructive", destroy).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("Zino shares demo-media/downloads. Remove its share first."));
    assert!(page.contains("<h1>Review: "));
    assert!(page.contains(r#"<a href="/shares" hx-boost="false">Open Shares</a>"#));
    assert!(!page.contains("data-command"));
}

#[tokio::test]
async fn a_client_the_server_skips_is_named_and_the_draft_stays() {
    let site = Site::open().await;
    let before = site.exported();
    site.nas
        .exports(|server| server.skips.push("typo.lan".into()));
    site.save(&format!("{PHOTOS}&read=typo.lan%0A10.20.0.7"))
        .await;
    let review = site.review().await;
    let (status, page) = site.apply(&review).await;
    assert_ne!(status, StatusCode::OK);
    assert_eq!(reason(&page), "export_refused");
    assert!(page.contains("typo.lan") && page.contains("Not done"));
    assert_eq!(site.exported().0, before.0);
    assert!(!site.exported().1.contains(PATH));
    assert!(site.drafts().await);
}

#[tokio::test]
async fn a_wrong_client_returns_to_the_form_with_the_input() {
    let site = Site::open().await;
    let form = format!("{PHOTOS}&write=10.20.0.300&read=nas.lan&trust_root=on");
    let (status, page) = site.post("/shares/export", &form).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{page}");
    assert_eq!(reason(&page), "invalid");
    assert!(page.contains("10.20.0.300") && page.contains("nas.lan"));
    assert_eq!(chosen(&page, "trust_root"), "on");
    assert_eq!(chosen(&page, "asynchronous"), "off");
    assert!(!site.drafts().await);
    let (_, line) = site
        .post("/shares/export/line", &format!("{PHOTOS}&read=nas.lan"))
        .await;
    assert!(
        line.contains(&format!("{PATH} nas.lan(ro,{OPTIONS})")),
        "{line}"
    );
    let (_, line) = site.post("/shares/export/line", PHOTOS).await;
    assert!(!line.contains(PATH));
}

#[tokio::test]
async fn risky_options_are_repeated_in_the_review() {
    for (form, warned) in [
        ("", None),
        (
            "&trust_root=on",
            Some("Root on a client can read and change every file."),
        ),
        (
            "&asynchronous=on",
            Some("A crash of this host can lose data"),
        ),
        (
            "&trust_root=on&asynchronous=on",
            Some("change every file. A crash of this host can lose"),
        ),
    ] {
        let site = Site::open().await;
        site.save(&format!("{PHOTOS}&read=*{form}")).await;
        let review = site.review().await;
        match warned {
            Some(text) => assert!(review.contains(text), "{form}"),
            None => assert!(!review.contains("Root on a client") && !review.contains("crash")),
        }
    }
}

#[tokio::test]
async fn what_others_define_is_not_offered_for_change() {
    let site = Site::open().await;
    let (_, page) = site.get("/shares").await;
    assert!(!page.contains("/shares/remove") && !page.contains(">Change</a"));
    // Another file already exports it.
    let films = "dataset=demo-media/library/films&read=*";
    let (status, page) = site.post("/shares/export", films).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(page.contains(EXPORTS), "{page}");
    // It is locked, so clients would fill the directory below.
    let (status, page) = site.get("/shares/export?dataset=demo-media/private").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("is not mounted"));

    site.nas
        .exports(|server| server.replace(Some("/srv/media/photos *(rw,insecure)\n".into())));
    let (_, page) = site.get("/shares").await;
    assert!(page.contains("Zino, changed by hand") && !page.contains("/shares/remove"));
    let (status, page) = site
        .post("/shares/export", &format!("{PHOTOS}&read=*"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("was changed by hand"), "{page}");
}

#[tokio::test]
async fn a_stopped_server_is_named_in_the_review() {
    let site = Site::open().await;
    site.nas.exports(|server| server.files.nfsd_runs = false);
    site.save(&format!("{PHOTOS}&read=*")).await;
    let review = site.review().await;
    assert!(review.contains("The NFS server is not running."));
}

#[tokio::test]
async fn the_nfs_server_restarts_after_a_review() {
    let site = Site::open().await;
    let button = async || {
        site.get("/shares")
            .await
            .1
            .contains(r#"action="/shares/restart-nfs""#)
    };
    assert!(button().await);
    // It concerns the host, not one dataset.
    let (_, page) = site.get("/datasets/demo-media/photos?tab=sharing").await;
    assert!(!page.contains("Restart NFS server"));
    let restart = async || site.post("/shares/restart-nfs", "").await;
    let (status, review) = restart().await;
    assert_eq!(status, StatusCode::OK, "{review}");
    for text in [
        "/usr/bin/systemctl restart nfs-server",
        "This interrupts every NFS client.",
        "Also becomes active: /srv/media/projects for 10.20.0.15 (rw), from /etc/exports",
        "Ends, because no file defines it: /srv/media/exchange for 10.20.0.0/24",
    ] {
        assert!(review.contains(text), "{text}: {review}");
    }

    // Someone loads the files meanwhile, so the review is out of date.
    site.nas.exports(|server| server.load());
    let (status, page) = site.apply(&review).await;
    assert_eq!((status, reason(&page)), (StatusCode::CONFLICT, "changed"));

    let (_, review) = restart().await;
    assert!(!review.contains("Also becomes active"));
    let (status, done) = site.apply(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done.contains("Done: restart NFS server"));
    assert!(done.contains("The NFS server is running again."));

    let (_, review) = restart().await;
    site.nas.exports(|server| server.returns = false);
    let (_, page) = site.apply(&review).await;
    assert!(page.contains("the NFS server does not run"), "{page}");
    assert!(!button().await);
    let (status, page) = restart().await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("The NFS server is not running."));
}

#[tokio::test]
async fn the_owner_of_a_top_directory_is_reviewed_by_name() {
    let site = Site::open().await;
    let (status, form) = site.get(&format!("/shares/directory?{PHOTOS}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        form.contains("owner root (0), group root (0), mode 0755"),
        "{form}"
    );
    // System accounts are not offered.
    assert!(form.contains("alex (1000)") && form.contains("family (1100)"));
    assert!(!form.contains("nobody"));
    let chosen = |form: &str, value: &str| {
        let option = format!(r#"<option value="{value}" selected>"#);
        form.matches(&option).count()
    };
    assert_eq!((chosen(&form, "read"), chosen(&form, "0")), (2, 2));
    for (value, label) in [
        ("write", "read and write"),
        ("read", "read"),
        ("none", "no access"),
    ] {
        let option = format!(r#"<option value="{value}""#);
        let options = form.split(&option).skip(1);
        let shown = options.map(|rest| rest.split_once('>').unwrap().1.trim_start());
        let shown: Vec<_> = shown.map(|text| text.starts_with(label)).collect();
        assert!(shown.len() > 2 && shown.iter().all(|fits| *fits), "{value}");
    }
    assert_eq!(form.matches(r#"<option value="0""#).count(), 2);

    let same = format!("{PHOTOS}&owner=0&group=0&group_right=read&others_right=read");
    let (status, page) = site.post("/shares/directory", &same).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(page.contains("are already like this"));

    let wanted =
        format!("{PHOTOS}&owner=1000&group=1100&group_right=write&others_right=none&keep_group=on");
    let (status, review) = site.post("/shares/directory", &wanted).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert!(review.contains("owner alex (1000), group family (1100), mode 2770"));
    assert!(review.contains("chown 1000:1100 /srv/media/photos\nchmod 2770 /srv/media/photos"));
    let (status, done) = site.apply(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let (_, form) = site.get(&format!("/shares/directory?{PHOTOS}")).await;
    assert!(form.contains("Now: owner alex (1000), group family (1100), mode 2770"));
    assert_eq!((chosen(&form, "write"), chosen(&form, "none")), (1, 1));
    // Someone else changes it between review and Apply.
    let mine = format!("{PHOTOS}&owner=1001&group=1100&group_right=write&others_right=none");
    let (_, review) = site.post("/shares/directory", &mine).await;
    let (_, other) = site.post("/shares/directory", &same).await;
    assert_eq!(site.apply(&other).await.0, StatusCode::OK);
    let (status, page) = site.apply(&review).await;
    assert_ne!(status, StatusCode::OK);
    assert_eq!(reason(&page), "changed");
    // An owner without an account stays a choice.
    let gone = format!("{PHOTOS}&owner=4711&group=0&group_right=read&others_right=none");
    let (_, review) = site.post("/shares/directory", &gone).await;
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    let (_, form) = site.get(&format!("/shares/directory?{PHOTOS}")).await;
    assert_eq!((chosen(&form, "4711"), chosen(&form, "read")), (1, 1));
}

#[tokio::test]
async fn a_helper_without_the_grant_explains_how_to_get_it() {
    // This helper changes datasets, but was started without --shares.
    let lab = lab();
    let cookie = session(&lab.router).await;
    let (_, page) = text(
        &lab.router,
        "/shares/export?dataset=tank/media",
        Some(&cookie),
    )
    .await;
    assert_eq!(reason(&page), "shares_not_granted");
    assert!(
        page.contains("Start it again with <code>--shares</code> after the datasets"),
        "{page}"
    );

    let site = Site::open().await;
    let (_, page) = site.get("/shares/export?dataset=demo-backup/replica").await;
    assert_eq!(reason(&page), "outside_grant");
    let (_, page) = site.get("/datasets/demo-backup/replica?tab=sharing").await;
    assert!(page.contains("only in demo-media") && !page.contains("Export over NFS"));
}

#[tokio::test]
async fn an_export_of_another_file_is_taken_over_once_it_is_gone() {
    let site = Site::open().await;
    const FILMS: &str = "dataset=demo-media/library/films";
    site.nas.exports(|server| {
        let files = server.files.exports.as_mut().unwrap();
        files[0].1 = files[0].1.replace("(ro,mountpoint)", "(ro,all_squash)");
    });
    let form = "/shares/export?dataset=demo-media/library/films";
    let (_, page) = site
        .get("/datasets/demo-media/library/films?tab=sharing")
        .await;
    assert!(page.contains("Take over") && page.contains(form), "{page}");
    let (_, all) = site.get("/shares").await;
    assert!(all.contains("Take over") && all.contains(form), "{all}");

    let (_, page) = site.get(form).await;
    for part in [
        "Remove from /etc/exports:",
        "/srv/media/library/films 10.20.0.0/24(ro,all_squash)",
        "<code>all_squash</code>",
        "can let in more than this one",
        "\n10.20.0.0/24</textarea",
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    assert!(!page.contains("/srv/media/projects"));

    let input = format!("{FILMS}&read=10.20.0.0/24%0A10.20.0.9");
    let (status, page) = site.post("/shares/export", &input).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{page}");
    assert!(page.contains("/etc/exports already exports /srv/media/library/films."));
    assert!(page.contains("10.20.0.9") && page.contains("Remove from /etc/exports:"));
    assert!(!site.drafts().await);

    site.nas.exports(|server| {
        let files = server.files.exports.as_mut().unwrap();
        files.retain(|(path, _)| path != EXPORTS);
    });
    site.save(&input).await;
    let review = site.review().await;
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    assert!(site.exported().1.contains("films\t10.20.0.9(ro"));
    let (_, page) = site.get(form).await;
    assert!(!page.contains("data-section=\"foreign\""));
}

#[tokio::test]
async fn what_openzfs_shares_names_its_command() {
    let site = Site::open().await;
    let (_, page) = site
        .get("/shares/export?dataset=demo-media/library/series")
        .await;
    assert!(page.contains("zfs set sharenfs=off demo-media/library/series"));
    assert!(page.contains("\n10.20.0.0/24</textarea"));
    assert!(!page.contains("Not taken over"));
    // What only the server knows has no line to remove, and a locked one is not mounted.
    for name in ["exchange", "private"] {
        let tab = format!("/datasets/demo-media/{name}?tab=sharing");
        let (_, page) = site.get(&tab).await;
        assert!(page.contains("data-section=\"shares\""));
        assert!(!page.contains("Take over"), "{name}");
    }
}

#[tokio::test]
async fn a_samba_share_of_another_file_is_taken_over_once_it_is_gone() {
    let site = Site::open().await;
    site.nas.samba(|samba| {
        let (mine, more) = (
            "write list = alex\n",
            "\tcomment = Our photos\n\tpassword = geheim\n",
        );
        samba.main = samba.main.replace(mine, &format!("{mine}{more}"));
    });
    // Taking it over keeps the options for Mac clients of the other shares.
    let mac = "dataset=demo-media/downloads&share=&name=downloads&access:kim=read&mac=on";
    let (status, _) = site.post("/shares/smb", mac).await;
    assert_eq!(status, StatusCode::OK);
    let (_, page) = site
        .get("/shares/smb?dataset=demo-media/photos&share=photos")
        .await;
    let checkbox = page.split(r#"name="mac""#).nth(1).unwrap();
    assert!(
        checkbox.split_once('>').unwrap().0.contains("checked"),
        "{page}"
    );
    site.post("/shares/discard", "").await;
    let form = "/shares/smb?dataset=demo-media/photos&amp;share=photos";
    let (_, page) = site.get("/datasets/demo-media/photos?tab=sharing").await;
    assert!(page.contains("Take over"), "{page}");
    let (_, page) = site.get(&form.replace("&amp;", "&")).await;
    for part in [
        "from /etc/samba/smb.conf or a file it includes:",
        "<code>[photos]</code>",
        "comment = Our photos",
        "<code>password</code>",
        r#"name="share" value="photos""#,
    ] {
        assert!(page.contains(part), "{part}: {page}");
    }
    assert!(!page.contains("geheim"));
    let write = r#"<option value="write" selected"#;
    assert_eq!(page.matches(write).count(), 1);

    // Another name would only add a second share.
    let input =
        |name| format!("{PHOTOS}&share=photos&name={name}&access:alex=write&access:kim=read");
    for name in ["photos", "pictures"] {
        let (status, page) = site.post("/shares/smb", &input(name)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{page}");
        assert!(page.contains("Zino does not define the share photos."));
        assert!(page.contains(&format!(r#"value="{name}""#)), "{page}");
    }
    assert!(!site.drafts().await);

    site.nas.samba(|samba| {
        let (before, rest) = samba.main.split_once("[photos]").unwrap();
        let after = rest.split_once("[music]").unwrap().1;
        samba.main = format!("{before}[music]{after}");
    });
    let (status, page) = site.post("/shares/smb", &input("pictures")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let review = site.review().await;
    let added = difference(&review);
    assert_eq!(added[0], "+ [pictures]");
    assert!(added.iter().all(|line| line.starts_with("+ ")), "{added:?}");
}
