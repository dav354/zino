//! The NFS server on the Shares page: its clients, versions and threads.

use axum::http::{Method, StatusCode};

use super::{Site, htmx, lab};
use crate::common::router::{reason, session, text};
use zino_core::share::{NFS_CONF, NfsVersion, OWN_NFS_CONF};

const FORM: &str = "/shares/nfs-settings";
const WANTED: &str = "threads=8&vers3=on&vers4.1=on&vers4.2=on";

impl Site {
    fn configure(&self, file: &str, text: Option<&str>) {
        self.nas
            .exports(|server| server.configure(file, text.map(Into::into)));
    }

    async fn settings(&self, fields: &str) -> (StatusCode, String) {
        self.post(FORM, fields).await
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
        "<dd>3, 4.0, 4.1, 4.2</dd>",
        "<dd>16</dd>",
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
    let (status, form) = site.get(FORM).await;
    assert_eq!(status, StatusCode::OK, "{form}");
    // The file waits for a restart, so its value will count.
    assert!(form.contains(r#"value="4""#) && form.contains("Set in /etc/nfs.conf."));
    assert_eq!(form.matches("checked").count(), 4);

    let (status, review) = site.settings(WANTED).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    for text in [
        "+ threads=8\n+ vers3=y\n+ vers4.0=n\n+ vers4.1=y\n+ vers4.2=y",
        "/usr/bin/systemctl restart nfs-server",
        "Threads: 8 instead of 16",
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

    let (_, form) = site.get(FORM).await;
    assert!(form.contains(r#"value="8""#) && !form.contains("Set in"));
    assert_eq!(form.matches("checked").count(), 3);
    let (status, same) = site.settings(WANTED).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(same.contains("already runs like this"), "{same}");
    let (_, review) = site.settings(&format!("{WANTED}&vers4.0=on")).await;
    assert!(review.contains("- vers4.0=n\n+ vers4.0=y"), "{review}");
    assert!(review.contains("New: NFS 4.0") && !review.contains("threads=8"));
    // Someone else changes the server meanwhile.
    site.nas
        .exports(|exports| exports.server.settings.threads = 2);
    let (status, page) = site.apply(&review).await;
    assert_eq!((status, reason(&page)), (StatusCode::CONFLICT, "changed"));
}

#[tokio::test]
async fn settings_that_cannot_count_are_refused_in_the_form() {
    let site = Site::open().await;
    for (fields, why) in [
        ("threads=8", "Leave at least one version on."),
        ("threads=&vers3=on", "Choose between 1 and 1024 threads."),
        (
            "threads=9999&vers3=on",
            "Choose between 1 and 1024 threads.",
        ),
    ] {
        let (status, page) = site.settings(fields).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{page}");
        assert!(page.contains(why) && !page.contains("Nothing was planned"));
    }
    let (status, _) = site.settings("threads=8&vers3=on&port=1").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let later = "/etc/nfs.conf.d/zz.conf";
    site.configure(later, Some("[nfsd]\nvers4.0=y\n"));
    let (_, page) = site.settings(WANTED).await;
    assert!(page.contains(&format!("{later} sets vers4.0")), "{page}");
    // What was entered stays.
    assert!(page.contains(r#"value="8""#));
    assert_eq!(page.matches("checked").count(), 3);
    site.configure(later, None);

    site.configure(OWN_NFS_CONF, Some("[nfsd]\nthreads=3\n"));
    let (status, page) = site.settings(WANTED).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("zino.conf was changed by hand"), "{page}");
}

#[tokio::test]
async fn a_server_that_ignores_new_settings_gets_the_former_ones_back() {
    let site = Site::open().await;
    let (_, review) = site.settings(WANTED).await;
    site.nas
        .exports(|exports| exports.ignores = vec!["threads"]);
    let (_, page) = site.apply(&review).await;
    assert_eq!(reason(&page), "settings_refused");
    assert!(page.contains("The former ones are back."));
    assert!(page.contains("threads=8, because the server runs with 16"));
    let (_, review) = site.settings(WANTED).await;
    site.nas.exports(|exports| exports.loads = 0);
    let (_, page) = site.apply(&review).await;
    assert!(page.contains("the server did not restart"), "{page}");
    assert_eq!(site.nas.exports(|e| e.own_conf().map(str::to_owned)), None);
}
