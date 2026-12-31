//! The NFS server on the Shares page: its clients, versions and threads.

use axum::http::{Method, StatusCode};

use super::{Site, htmx, lab};
use crate::common::router::{reason, session, text};
use zino_core::share::{NFS_CONF, NfsVersion, OWN_NFS_CONF};

const CHANGE: &str = "/shares/nfs/change";
/// Eight threads, and all versions except NFS 4.0.
const WANTED: [&str; 2] = ["name=threads&value=8", "name=vers4.0"];

impl Site {
    fn configure(&self, file: &str, text: Option<&str>) {
        self.nas
            .exports(|server| server.configure(file, text.map(Into::into)));
    }

    async fn draft(&self, changes: &[&str]) {
        for form in changes {
            let (status, page) = self.post(CHANGE, form).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            assert!(page.contains("Saved in the draft"), "{page}");
        }
    }

    async fn reviewed(&self) -> (StatusCode, String) {
        self.post("/shares/nfs/review", "").await
    }

    async fn setting(&self, name: &str) -> String {
        let (_, page) = self.get("/shares/nfs").await;
        let row = format!(r#"data-setting="{name}""#);
        let row = page.split(&row).nth(1).unwrap();
        row.split("</tr>").next().unwrap().replace("<wbr />", "")
    }
}

/// What the page loads after it is there.
async fn part(site: &Site) -> (StatusCode, String) {
    let target = [("hx-target", "nfs-server")];
    let cookie = Some(site.cookie.as_str());
    let reply = htmx(
        &site.router,
        Method::GET,
        "/shares/nfs",
        cookie,
        &target,
        "",
    )
    .await;
    (reply.status, reply.body)
}

#[tokio::test]
async fn connected_clients_load_after_the_page() {
    let site = Site::open().await;
    let (_, page) = site.get("/shares").await;
    assert!(page.contains(r#"hx-get="/shares/nfs""#) && !page.contains("Linux NFSv4.2 desk"));
    let (status, part) = part(&site).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!part.contains("<html"), "{part}");
    let words = part.split_whitespace().collect::<Vec<_>>().join(" ");
    for text in [
        r#"id="value-threads""#,
        r#"aria-label="Edit vers4.2""#,
        "<td>10.20.0.15</td> <td>4.2</td> <td>Linux NFSv4.2 desk</td>",
        "<td>10.20.0.16</td> <td>4.0</td>",
        "Clients with NFS 3 are not listed.",
    ] {
        assert!(words.contains(text), "{text}: {words}");
    }
    assert!(!words.contains("No client") && !words.contains("There are more"));
    // Without scripts the link opens a page of its own.
    let (status, page) = site.get("/shares/nfs").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("<html") && page.contains("Linux NFSv4.2 desk"));

    site.nas.exports(|exports| {
        exports.server.clients.clear();
        exports.server.more = true;
    });
    let (_, page) = site.get("/shares/nfs").await;
    assert!(page.contains("No client with NFS 4 is connected."));
    assert!(page.contains("There are more clients."));
    site.nas.exports(|exports| exports.files.nfsd_runs = false);
    let (_, page) = site.get("/shares").await;
    assert!(!page.contains("/shares/nfs"), "{page}");
}

#[tokio::test]
async fn without_the_grant_the_page_only_says_so() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let (status, _) = text(&lab.router, "/shares/nfs", None).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (status, page) = text(&lab.router, "/shares/nfs", Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("does not change shares"), "{page}");
    let target = [("hx-target", "nfs-server")];
    let cookie = Some(cookie.as_str());
    let reply = htmx(&lab.router, Method::GET, "/shares/nfs", cookie, &target, "").await;
    assert_eq!(
        (reply.status, reply.body.as_str()),
        (StatusCode::NO_CONTENT, "")
    );
}

#[tokio::test]
async fn versions_and_threads_change_with_a_restart_after_a_review() {
    let site = Site::open().await;
    site.configure(NFS_CONF, Some("[nfsd]\nthreads=4\n"));
    let (status, form) = site.get("/shares/nfs/change?name=threads").await;
    assert_eq!(status, StatusCode::OK, "{form}");
    // The file waits for a restart, so its value will count.
    assert!(form.contains(r#"value="4""#), "{form}");
    assert!(form.contains("Running: 16. Saved: 4 in /etc/nfs.conf."));
    assert!(site.setting("threads").await.contains("after a restart"));
    let (_, form) = site.get("/shares/nfs/change?name=vers4.0").await;
    assert!(form.contains("checked"));

    site.draft(&WANTED).await;
    assert!(site.setting("threads").await.contains("→ 8"));
    assert!(site.setting("vers4.0").await.contains("→ off"));
    let (_, page) = site.get("/").await;
    assert!(page.contains(r#"aria-label="Draft of the NFS server""#));
    let (status, review) = site.reviewed().await;
    assert_eq!(status, StatusCode::OK, "{review}");
    for text in [
        "+ threads=8\n+ vers3=y\n+ vers4.0=n\n+ vers4.1=y\n+ vers4.2=y",
        "/usr/bin/systemctl restart nfs-server",
        "threads: 8 instead of 16",
        "No longer offered: NFS 4.0",
        "Uses a version that ends: 10.20.0.16",
        "for about two minutes: 10.20.0.16.",
        "Also becomes active: /srv/media/projects for 10.20.0.15 (rw), from /etc/exports",
    ] {
        assert!(review.contains(text), "{text}: {review}");
    }
    assert!(!review.contains("New: NFS"));
    let (status, done) = site.apply(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done.contains("Done: change NFS server"));
    assert!(done.contains("runs with the new settings"));
    let (own, server) = site.nas.exports(|exports| {
        let own = exports.own_conf().unwrap().to_owned();
        (own, exports.server.settings.clone())
    });
    assert_eq!(own, server.write());
    assert_eq!(server.threads, 8);
    assert!(!server.versions.contains(&NfsVersion::V4_0));

    let threads = site.setting("threads").await;
    assert!(threads.contains("zino.conf") && !threads.contains("→"));
    // What is already like this leaves the draft empty.
    let (_, same) = site.post(CHANGE, WANTED[0]).await;
    assert!(same.contains("so the draft is empty"), "{same}");
    let (status, same) = site.reviewed().await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(same.contains("already runs like this"), "{same}");
    site.draft(&["name=vers4.0&value=on"]).await;
    let (_, review) = site.reviewed().await;
    assert!(review.contains("- vers4.0=n\n+ vers4.0=y"), "{review}");
    assert!(review.contains("New: NFS 4.0") && !review.contains("threads=8"));
    // Someone else changes the server meanwhile.
    site.nas
        .exports(|exports| exports.server.settings.threads = 2);
    let (_, page) = site.apply(&review).await;
    assert_eq!(reason(&page), "changed");
    assert!(page.contains("threads: 8 instead of 2") && page.contains(r#"name="plan""#));
}

#[tokio::test]
async fn settings_that_cannot_count_are_refused_at_their_field() {
    let site = Site::open().await;
    site.draft(&["name=vers3", "name=vers4.0", "name=vers4.1"])
        .await;
    for (form, value, why) in [
        ("name=vers4.2", "", "Leave at least one version on."),
        (
            "name=threads&value=",
            r#"value="""#,
            "Choose between 1 and 1024 threads.",
        ),
        (
            "name=threads&value=9999",
            r#"value="9999""#,
            "Choose between 1 and 1024 threads.",
        ),
    ] {
        let (status, page) = site.post(CHANGE, form).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{page}");
        assert!(page.contains(why) && !page.contains("Nothing was planned"));
        // What was entered stays.
        assert!(page.contains(value) && page.contains(r#"aria-invalid="true""#));
    }
    let (status, _) = site.post(CHANGE, "name=port&value=1").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = site.post("/shares/nfs/discard", "").await;
    assert_eq!(status, StatusCode::SEE_OTHER);

    let later = "/etc/nfs.conf.d/zz.conf";
    site.configure(later, Some("[nfsd]\nvers4.0=y\n"));
    let (_, page) = site.post(CHANGE, WANTED[1]).await;
    assert!(page.contains(&format!("{later} sets vers4.0")), "{page}");
    site.configure(later, None);

    site.configure(OWN_NFS_CONF, Some("[nfsd]\nthreads=3\n"));
    let (status, page) = site.post(CHANGE, WANTED[0]).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("zino.conf was changed by hand"), "{page}");
}

#[tokio::test]
async fn one_setting_leaves_the_draft_in_its_cell() {
    let site = Site::open().await;
    site.draft(&WANTED).await;
    let ask = async |method, uri: &str, form: &str| {
        let target = [("hx-request", "true"), ("hx-target", "value-vers4-0")];
        let cookie = Some(site.cookie.as_str());
        htmx(&site.router, method, uri, cookie, &target, form).await
    };
    let reply = ask(Method::GET, "/shares/nfs/change?name=vers4.0", "").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains(r#"type="checkbox""#) && !reply.body.contains("<main"));
    assert!(!reply.body.contains("checked"), "{}", reply.body);
    let reply = ask(Method::POST, "/shares/nfs/remove", "name=vers4.0").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("1 change to the NFS server"));
    assert!(reply.body.contains(r#"id="value-vers4-0""#) && !reply.body.contains("→"));
    let (status, _) = site.post("/shares/nfs/remove", "name=threads").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (_, page) = site.get("/").await;
    assert!(!page.contains("Draft of the NFS server"));
}

/// The drafts are separate, and a review notices what the other one changed.
#[tokio::test]
async fn shares_and_settings_change_one_after_the_other() {
    let site = Site::open().await;
    let export = "dataset=demo-media%2Fphotos&read=10.20.0.9";
    let (status, page) = site.post("/shares/export", export).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    site.draft(&WANTED).await;
    let (_, page) = site.get("/").await;
    for what in ["shares", "the NFS server"] {
        assert!(page.contains(&format!(r#"aria-label="Draft of {what}""#)));
    }
    let (_, settings) = site.reviewed().await;
    let (_, shares) = site.post("/shares/review", "").await;
    let (status, done) = site.apply(&shares).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    // Only the shares left their draft.
    let (_, page) = site.get("/").await;
    assert!(!page.contains("Draft of shares") && page.contains("Draft of the NFS server"));
    let (status, page) = site.apply(&settings).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let done = match page.contains(r#"name="plan""#) {
        // The exports changed what a restart does, so it is reviewed again.
        true => site.apply(&page).await.1,
        false => page,
    };
    assert!(done.contains("runs with the new settings"), "{done}");
    let threads = site.nas.exports(|exports| exports.server.settings.threads);
    assert_eq!(threads, 8);
    assert!(!site.get("/").await.1.contains("Draft of the NFS server"));
}

#[tokio::test]
async fn a_server_that_ignores_new_settings_gets_the_former_ones_back() {
    let site = Site::open().await;
    site.draft(&WANTED).await;
    let (_, review) = site.reviewed().await;
    site.nas
        .exports(|exports| exports.ignores = vec!["threads"]);
    let (_, page) = site.apply(&review).await;
    assert_eq!(reason(&page), "settings_refused");
    assert!(page.contains("The former ones are back."));
    assert!(page.contains("threads=8, because the server runs with 16"));
    // The draft is still there.
    let (_, review) = site.reviewed().await;
    site.nas.exports(|exports| exports.loads = 0);
    let (_, page) = site.apply(&review).await;
    assert!(page.contains("the server did not restart"), "{page}");
    assert_eq!(site.nas.exports(|e| e.own_conf().map(str::to_owned)), None);
}
