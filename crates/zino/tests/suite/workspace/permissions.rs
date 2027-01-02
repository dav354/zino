//! ACLs of a top directory, from the form to Apply.

use axum::http::StatusCode;

use super::Site;
use crate::common::router::reason;
use zino_core::acl::{Acl, Permissions};
use zino_core::change::Owner;

const LIBRARY: &str = "dataset=demo-media/library";
const ROOT: &str = "owner=0&group=0&group_right=read&others_right=none";

impl Site {
    async fn permissions_form(&self) -> String {
        let (status, form) = self.get(&format!("/shares/directory?{LIBRARY}")).await;
        assert_eq!(status, StatusCode::OK, "{form}");
        form
    }

    async fn preview(&self, entries: &str) -> (StatusCode, String) {
        let fields = format!("{LIBRARY}&{ROOT}{entries}");
        self.post("/shares/directory", &fields).await
    }
}

/// The label of the chosen option of a field.
fn chosen<'a>(form: &'a str, field: &str) -> Option<&'a str> {
    let select = form.split(&format!(r#"name="{field}""#)).nth(1)?;
    let options = select.split("</select>").next()?;
    let option = options.split(" selected>").nth(1)?;
    Some(option.split("</option>").next()?.trim())
}

#[tokio::test]
async fn directory_links_only_name_listed_people_and_shared_groups() {
    let site = Site::open().await;
    let top = Permissions::granting(
        Owner {
            uid: 1000,
            gid: 1100,
            mode: 0o750,
        },
        [(4711, 5)].into(),
        [(0, 5)].into(),
    );
    site.nas.set_top("demo-media/library", top);
    let (_, page) = site.get("/datasets/demo-media/library?tab=sharing").await;
    assert!(page.contains(r#"href="/accounts#account:alex""#));
    assert!(page.contains(r#"href="/accounts#group:family""#));
    assert!(page.contains("4711"));
    assert_eq!(page.matches("/accounts#").count(), 2);
}

#[tokio::test]
async fn accounts_and_groups_get_access_of_their_own() {
    let site = Site::open().await;
    let form = site.permissions_form().await;
    for (field, label) in [
        ("user:1000", Some("no entry")),
        ("user:1001", Some("no entry")),
        ("group:1100", Some("no entry")),
        // Root, the system, and the group of a single account.
        ("user:0", None),
        ("user:65534", None),
        ("group:1000", None),
    ] {
        assert_eq!(chosen(&form, field), label, "{field}");
    }
    assert!(form.contains("Group family (1100)"));

    // The entry of the owner would never count.
    let entries = "&keep_group=on&user:0=read&user:1000=write&user:1001=&group:1100=read";
    let (status, review) = site.preview(entries).await;
    assert_eq!(status, StatusCode::OK, "{review}");
    for line in [
        "Now: owner root (0), group root (0), mode 0755",
        "Then: owner root (0), group root (0), mode 2770, the group: read, alex (1000): read and write, group family (1100): read",
        "ACLs begin to count in demo-media/library, demo-media/library/audiobooks, demo-media/library/films, demo-media/library/music, demo-media/library/series.",
        "zfs set -- acltype=posix demo-media/library",
        "setfacl --set u::rwx,u:1000:rwx,g::r-x,g:1100:r-x,m::rwx,o::---,d:u::rwx,",
        "New files and directories get the same access.",
    ] {
        assert!(review.contains(line), "{line}: {review}");
    }
    assert!(!review.contains("no longer inherit"));
    let (status, done) = site.apply(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(
        done.contains(r#"href="/shares" aria-current="page""#),
        "{done}"
    );
    let form = site.permissions_form().await;
    for (field, label) in [
        ("user:1000", "read and write"),
        ("user:1001", "no entry"),
        ("group:1100", "read"),
        ("group_right", "read"),
    ] {
        assert_eq!(chosen(&form, field), Some(label), "{field}");
    }

    // ACLs are on by now, and what is there is no change.
    let (status, same) = site.preview(entries).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(same.contains("already like this"));
    let (_, review) = site.preview("&user:1001=none").await;
    assert!(!review.contains("begin to count") && !review.contains("acltype"));
    assert!(review.contains("kim (1001): no access"));
    assert!(!review.contains("no longer inherit"));

    // Without entries only the mode is left.
    let (_, review) = site.preview("").await;
    assert!(review.contains("New files no longer inherit an ACL."));
    assert!(review.contains("setfacl -b "));
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    let form = site.permissions_form().await;
    assert!(form.contains("Now: owner root (0), group root (0), mode 0750"));
}

#[tokio::test]
async fn what_the_form_does_not_show_stays_and_is_named() {
    let site = Site::open().await;
    let set = |mode, inherited| {
        let owner = Owner {
            uid: 0,
            gid: 0,
            mode,
        };
        let top = Permissions {
            inherited,
            ..Permissions::plain(owner)
        };
        site.nas.set_top("demo-media/library", top);
    };
    set(0o1777, None);
    let (_, review) = site.preview("").await;
    assert!(review.contains("mode 1750"), "{review}");
    set(0o750, Some((0o770, Acl::default())));
    let form = site.permissions_form().await;
    assert!(form.contains("mode 0750; new files get other access"));

    // The special bits are not part of what new files get.
    let mut same = Permissions::granting(
        Owner {
            uid: 0,
            gid: 0,
            mode: 0o2770,
        },
        [(1000, 7)].into(),
        [].into(),
    );
    same.owner.mode |= 0o2000;
    site.nas.set_top("demo-media/library", same);
    let form = site.permissions_form().await;
    assert!(form.contains("mode 2770"), "{form}");
    assert!(!form.contains("new files get other access"));
}

#[tokio::test]
async fn unusual_entries_stay_and_a_mask_takes_nothing_back() {
    let site = Site::open().await;
    assert!(site.nas.by_hand("set -- acltype=posix demo-media/library"));
    let acl = Acl {
        group: 7,
        mask: Some(5),
        users: [(1000, 7), (4711, 1)].into(),
        groups: [(4712, 0)].into(),
    };
    site.nas.set_acl("demo-media/library", acl);
    let form = site.permissions_form().await;
    for (field, label) in [
        // Both are limited by the mask, which Zino widens for other entries.
        ("user:1000", "read"),
        ("group_right", "read"),
        ("user:4711", "enter only"),
        ("group:4712", "no access"),
    ] {
        assert_eq!(chosen(&form, field), Some(label), "{field}");
    }
    let entries = "&user:1000=read&user:1001=write&user:4711=1&group:4712=none";
    let (_, review) = site.preview(entries).await;
    assert!(review.contains("alex (1000): read, kim (1001): read and write, 4711: enter only"));
    assert!(review.contains("group 4712: no access"));
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);

    // Someone else was faster.
    let (_, review) = site.preview("&user:1000=read").await;
    site.nas.set_acl("demo-media/library", Acl::default());
    let (_, page) = site.apply(&review).await;
    assert_eq!(reason(&page), "changed");
}

#[tokio::test]
async fn a_made_up_form_is_refused() {
    let site = Site::open().await;
    for entries in [
        "&user:1000=8",
        "&user:1000=all",
        "&user:anna=read",
        "&other:1=read",
        "&more=1",
        "&keep_group=yes",
    ] {
        let (status, _) = site.preview(entries).await;
        assert!(status.is_client_error(), "{entries}");
    }
    let highest = format!("&user:{}=read", u32::MAX);
    assert_eq!(site.preview(&highest).await.0, StatusCode::BAD_REQUEST);
}
