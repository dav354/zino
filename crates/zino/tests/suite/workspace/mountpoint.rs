//! The mountpoint of a filesystem, from the form to Apply.

use axum::http::{Method, StatusCode};

use super::{DIALOG, Site, Trouble, htmx};
use crate::common::router::{plan_id, reason};
use zino_core::reason::Reason;

const LIBRARY: &str = "dataset=demo-media/library";

impl Site {
    async fn relocate(&self, path: &str) -> (StatusCode, String) {
        let body = format!("{LIBRARY}&mountpoint={path}");
        self.post("/changes/mountpoint", &body).await
    }

    async fn confirm(&self, review: &str) -> (StatusCode, String) {
        let body = format!("plan={}", plan_id(review));
        self.post("/changes/apply", &body).await
    }
}

#[tokio::test]
async fn a_filesystem_moves_and_inherits_again() {
    let site = Site::open().await;
    let (_, page) = site.get("/datasets/demo-media/library").await;
    assert!(page.contains(r#"href="/changes/mountpoint?dataset=demo-media/library""#));
    let form = format!("/changes/mountpoint?{LIBRARY}");
    let (status, page) = site.get(&form).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("/srv/media/library (Inherited from demo-media)"));
    assert!(page.contains(r#"placeholder="/srv/media/library""#));
    assert!(page.contains(
        r#"name="mountpoint"
  value="""#
    ));

    let body = format!("{LIBRARY}&mountpoint=/srv/my books");
    let (_, live) = site.post("/changes/mountpoint/commands", &body).await;
    let command = "zfs set -- &#39;mountpoint=/srv/my books&#39; demo-media/library";
    assert!(live.contains(command), "{live}");
    let (_, live) = site.post("/changes/mountpoint/commands", LIBRARY).await;
    assert!(live.contains("zfs inherit -- mountpoint demo-media/library"));

    let (status, review) = site.relocate("/srv/books").await;
    assert_eq!(status, StatusCode::OK, "{review}");
    for line in [
        "Review: move demo-media/library to /srv/books",
        "demo-media/library: /srv/media/library → /srv/books",
        "demo-media/library/films: /srv/media/library/films → /srv/books/films",
        "/usr/sbin/zfs set -- mountpoint=/srv/books demo-media/library",
        // Back to the form.
        r#"name="mountpoint" value="/srv/books""#,
    ] {
        assert!(review.contains(line), "{line}: {review}");
    }
    let (status, done) = site.confirm(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let (_, page) = site.get("/datasets/demo-media/library/films").await;
    assert!(page.replace("<wbr />", "").contains("/srv/books/films"));
    let (_, page) = site.get(&form).await;
    assert!(page.contains(r#"value="/srv/books""#), "{page}");

    let (_, review) = site.relocate("").await;
    assert!(review.contains("/usr/sbin/zfs inherit -- mountpoint demo-media/library"));
    assert_eq!(site.confirm(&review).await.0, StatusCode::OK);
    let (_, page) = site.get(&form).await;
    assert!(page.contains("/srv/media/library (Inherited from demo-media)"));
}

/// The page behind a dialog keeps an old reading, which a form must not repeat.
#[tokio::test]
async fn a_dialog_shows_what_another_terminal_changed_meanwhile() {
    let site = Site::open().await;
    site.get("/datasets/demo-media/library").await;
    // `serve` answers from one reading for a moment.
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    for command in [
        "set -- mountpoint=/srv/moved demo-media/library",
        "set -- atime=off demo-media/library",
    ] {
        assert!(site.nas.by_hand(command));
    }
    let dialog = async |form: &str, more: &str| {
        let uri = format!("/changes/{form}?{LIBRARY}{more}");
        let cookie = Some(site.cookie.as_str());
        htmx(&site.router, Method::GET, &uri, cookie, DIALOG, "")
            .await
            .body
    };
    let form = dialog("mountpoint", "").await;
    assert!(form.contains("/srv/moved (Local)"), "{form}");
    assert!(form.contains(r#"value="/srv/moved""#), "{form}");
    let form = dialog("create", "").await;
    assert!(form.contains("/srv/moved/"), "{form}");
    let form = dialog("property", "&property=atime").await;
    assert!(form.contains("off (Local)"), "{form}");
}

#[tokio::test]
async fn a_path_that_cannot_be_used_leads_back_to_the_form() {
    let site = Site::open().await;
    for (path, status, text) in [
        ("srv", StatusCode::BAD_REQUEST, "must start with /"),
        ("/srv/", StatusCode::BAD_REQUEST, "without a / at its end"),
        (
            "/etc/books",
            StatusCode::BAD_REQUEST,
            "belongs to the system",
        ),
        ("", StatusCode::CONFLICT, "mounted there already"),
        (
            "/srv/media/photos",
            StatusCode::CONFLICT,
            "is the mountpoint of demo-media/photos",
        ),
    ] {
        let (found, page) = site.relocate(path).await;
        assert_eq!(found, status, "{path}: {page}");
        assert!(page.contains(text), "{path}: {page}");
        assert!(page.contains(&format!(r#"value="{path}""#)), "{path}");
    }
    let body = "dataset=demo-media/gone&mountpoint=/srv/x";
    let (status, _) = site.post("/changes/mountpoint", body).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let line = "/srv/media/library/films 10.0.0.1(ro)\n".to_owned();
    site.nas.exports(|exports| exports.replace(Some(line)));
    let (status, page) = site.relocate("/srv/books").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&page), "shared");
    assert!(page.contains("Zino shares demo-media/library/films."));
    assert!(site.nas.ran().is_empty());
}

#[tokio::test]
async fn the_helper_has_the_last_word() {
    let site = Site::open().await;
    let (_, review) = site.relocate("/srv/books").await;
    site.nas.trouble(Trouble {
        mountpoint: Some(Reason::MountpointInUse),
        ..Trouble::default()
    });
    let (status, page) = site.confirm(&review).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("is not an empty directory"), "{page}");
    assert!(site.nas.ran().is_empty());

    site.fail("set -- mountpoint");
    let (_, review) = site.relocate("/srv/books").await;
    let (_, page) = site.confirm(&review).await;
    assert_eq!(reason(&page), "in_use");
    assert!(page.contains("move demo-media/library to /srv/books"));
    assert!(page.contains("Nothing moved."));
}

#[tokio::test]
async fn a_new_filesystem_can_have_a_path_of_its_own() {
    let site = Site::open().await;
    let (_, form) = site.get("/changes/create?dataset=demo-media").await;
    assert!(form.contains(r#"name="mountpoint""#));
    let (_, form) = site
        .get("/changes/create?dataset=demo-media&preset=general&choose=vm&mountpoint=/srv/x")
        .await;
    assert!(!form.contains(r#"name="mountpoint""#));

    let create =
        |path: &str| format!("dataset=demo-media&name=books&preset=general&mountpoint={path}");
    for path in ["/etc/books", "/srv/media/photos"] {
        let (_, page) = site.post("/changes/create", &create(path)).await;
        assert!(!page.contains("Nothing was planned."), "{path}");
        assert!(page.contains(r#"role="alert""#), "{path}");
        assert!(page.contains(&format!(r#"value="{path}""#)), "{path}");
        assert!(page.contains("<details open>"));
    }
    let volume = "dataset=demo-media&name=disk&preset=vm&size=16M&mountpoint=/srv/x";
    let (status, _) = site.post("/changes/create", volume).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, review) = site.post("/changes/create", &create("/srv/books")).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    let command = "/usr/sbin/zfs create -o mountpoint=/srv/books -- demo-media/books";
    assert!(review.contains(command) && review.contains("mountpoint=/srv/books (Local)"));
    assert!(review.contains(r#"name="mountpoint" value="/srv/books""#));
    site.nas.trouble(Trouble {
        mountpoint: Some(Reason::UnsafeMountpoint),
        ..Trouble::default()
    });
    let (_, page) = site.confirm(&review).await;
    assert_eq!(reason(&page), "unsafe_mountpoint");
    assert!(site.nas.ran().is_empty());
    site.nas.trouble(Trouble::default());
    let (_, review) = site.post("/changes/create", &create("/srv/books")).await;
    // Another terminal takes the path meanwhile.
    let other = "set -- mountpoint=/srv/books demo-media/photos";
    assert!(site.nas.by_hand(other));
    assert_ne!(site.confirm(&review).await.0, StatusCode::OK);
    assert!(site.nas.by_hand("inherit -- mountpoint demo-media/photos"));
    let (_, review) = site.post("/changes/create", &create("/srv/books")).await;
    let (status, done) = site.confirm(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let (_, page) = site.get("/datasets/demo-media/books").await;
    assert!(page.contains("/srv/books"));
}
