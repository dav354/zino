//! A filesystem, its permissions and its shares after one review.

use axum::http::StatusCode;

use super::{Site, lab};
use crate::common::nas::Trouble;
use crate::common::router::{plan_id, post, reason, session, text};
use zino_core::acl::Permissions;
use zino_core::change::Owner;

const INBOX: &str = "dataset=demo-media&name=inbox&preset=general";
const ACCESS: &str = "owner=0&group=0&group_right=read&others_right=none&user:1000=write";
const SMB: &str = "access:alex=write&access:kim=none&guests=none";
const NFS: &str = "write=10.20.0.15&read=";
const PATH: &str = "/srv/media/inbox";

fn all() -> String {
    format!("{INBOX}&{ACCESS}&{SMB}&share=&{NFS}")
}

impl Site {
    async fn plan(&self, form: &str) -> String {
        let (status, review) = self.post("/changes/create", form).await;
        assert_eq!(status, StatusCode::OK, "{review}");
        review
    }

    async fn refused(&self, form: &str) -> String {
        let (status, page) = self.post("/changes/create", form).await;
        assert!(status.is_client_error(), "{page}");
        assert!(!page.contains(r#"name="plan""#), "{page}");
        page
    }

    async fn create(&self, review: &str) -> (StatusCode, String) {
        let plan = format!("plan={}", plan_id(review));
        self.post("/changes/apply", &plan).await
    }

    async fn exists(&self) -> bool {
        self.get("/datasets/demo-media/inbox").await.0 == StatusCode::OK
    }
}

/// These parts of the page follow each other.
fn in_order(page: &str, parts: &[&str]) {
    let mut rest = page;
    for part in parts {
        let at = rest.find(part);
        rest = &rest[at.unwrap_or_else(|| panic!("{part}: {page}"))..];
    }
}

#[tokio::test]
async fn one_review_creates_grants_and_shares() {
    let site = Site::open().await;
    let (_, form) = site.get("/changes/create?dataset=demo-media").await;
    assert!(form.contains("<summary>Permissions and shares</summary>"));
    for field in [
        "owner",
        "user:1000",
        "share",
        "access:alex",
        "guests",
        "write",
    ] {
        assert!(form.contains(&format!(r#"name="{field}""#)), "{field}");
    }

    let review = site.plan(&all()).await;
    in_order(
        &review,
        &[
            "+ [inbox]",
            &format!("+ {PATH} 10.20.0.15(rw,"),
            "zfs create -- demo-media/inbox",
            "zfs set -- acltype=posix demo-media/inbox",
            &format!(
                "setfacl --set u::rwx,u:1000:rwx,g::r-x,m::rwx,o::---,d:u::rwx,d:u:1000:rwx,d:g::r-x,d:m::rwx,d:o::--- {PATH}"
            ),
            "smbcontrol smbd reload-config",
            "zfs set -- setuid=off devices=off demo-media/inbox",
            "exportfs -ra",
        ],
    );
    assert!(review.contains("Top directory: owner root (0), group root (0), mode 0770, the group: read, alex (1000): read and write"));
    assert!(review.contains("ACLs begin to count in demo-media/inbox."));
    assert!(review.contains("planned again once the filesystem exists"));
    // The reviewed permissions count, not those of a missing directory.
    assert!(!review.contains("do not allow it"), "{review}");
    // The form comes back as it was.
    for (name, value) in [("user:1000", "write"), ("write", "10.20.0.15")] {
        let field = format!(r#"name="{name}" value="{value}""#);
        assert!(review.contains(&field), "{field}");
    }
    assert!(!site.exists().await);

    let before = site.nas.ran().len();
    let (status, done) = site.create(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done.contains("each step") && done.contains("Open dataset"));
    assert_eq!(
        site.nas.ran()[before..],
        [
            "create -- demo-media/inbox",
            "set -- acltype=posix demo-media/inbox",
            "set -- setuid=off devices=off demo-media/inbox",
        ]
    );
    let own = site.nas.samba(|samba| samba.own.clone()).unwrap();
    assert!(own.contains("[inbox]") && own.contains(PATH), "{own}");
    let active = site.nas.exports(|server| server.active().to_owned());
    assert!(active.contains(&format!("{PATH}\t10.20.0.15(rw")));
    let (_, form) = site.get("/shares/directory?dataset=demo-media/inbox").await;
    assert!(form.contains("Now: owner root (0), group root (0), mode 0770"));
    assert!(!site.drafts().await);
}

#[tokio::test]
async fn the_form_keeps_what_was_entered() {
    let site = Site::open().await;
    let query = format!("/changes/create?{}&choose=media", all());
    let (status, form) = site.get(&query).await;
    assert_eq!(status, StatusCode::OK);
    in_order(&form, &["<details open>", "Permissions and shares"]);
    assert!(form.contains("\n10.20.0.15</textarea>"), "{form}");
    let alex = form.split(r#"name="access:alex""#).nth(1).unwrap();
    let chosen = alex.split(" selected>").nth(1).unwrap();
    assert!(chosen.trim_start().starts_with("read and write"));
    // The usual permissions alone are no change of their own.
    let usual = "owner=0&group=0&group_right=read&others_right=read&share=&write=&read=";
    let review = site.plan(&format!("{INBOX}&{usual}&guests=none")).await;
    assert!(!review.contains("chown") && !review.contains("planned again"));
    let shared = format!("{INBOX}&owner=0&group=0&group_right=read&others_right=read&{SMB}&share=");
    let review = site.plan(&shared).await;
    assert!(review.contains("+ [inbox]") && !review.contains("setfacl"));
    assert!(!review.contains("chown") && !review.contains("Top directory:"));
    // Without a file system there is nothing to share.
    let (_, form) = site
        .get("/changes/create?dataset=demo-media&preset=vm")
        .await;
    assert!(!form.contains("Permissions and shares"));
}

#[tokio::test]
async fn a_refused_share_names_what_is_done() {
    let site = Site::open().await;
    let review = site.plan(&all()).await;
    site.nas.samba(|samba| samba.loads = 0);
    let (status, page) = site.create(&review).await;
    assert!(!status.is_success());
    in_order(
        &page,
        &[
            "Done: the filesystem and the permissions. The SMB share failed: ",
            " Not tried: the NFS export.",
        ],
    );
    assert!(page.contains("Open dataset") && !page.contains("Back to the form"));
    assert!(site.exists().await);
    let (_, tasks) = site.get("/").await;
    assert!(tasks.contains("Done: the filesystem and the permissions."));
    let active = site.nas.exports(|server| server.active().to_owned());
    assert!(!active.contains(PATH));
}

#[tokio::test]
async fn nothing_follows_a_creation_that_failed() {
    let site = Site::open().await;
    let review = site.plan(&all()).await;
    site.fail("create");
    let (_, page) = site.create(&review).await;
    in_order(
        &page,
        &[
            "The filesystem failed: zfs reported a failure.",
            "Not tried: the permissions, the SMB share and the NFS export.",
        ],
    );
    assert!(page.contains("Back to the form") && !page.contains("Open dataset"));
    assert!(!site.exists().await);
}

#[tokio::test]
async fn what_differs_from_the_review_never_runs() {
    let site = Site::open().await;
    let review = site.plan(&all()).await;
    let top = Permissions::plain(Owner {
        uid: 0,
        gid: 0,
        mode: 0o700,
    });
    site.nas.trouble(Trouble {
        top: Some(top),
        ..Trouble::default()
    });
    let (status, page) = site.create(&review).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&page), "changed");
    assert!(page.contains("Done: the filesystem. The permissions failed: "));
    assert!(page.contains("Not tried: the SMB share and the NFS export."));
    assert_eq!(site.nas.samba(|samba| samba.own.clone()), None);

    // A difference that is known before the creation keeps that back too.
    let site = Site::open().await;
    let review = site.plan(&all()).await;
    site.nas.samba(|samba| {
        let share = "[inbox]\n\tpath = /srv/other\n\n[music]";
        samba.main = samba.main.replace("[music]", share);
    });
    let (_, page) = site.create(&review).await;
    assert_eq!(reason(&page), "changed");
    assert!(page.contains("already defines the share inbox. Nothing ran."));
    assert!(!site.exists().await);

    // So does one that leaves the share possible.
    let site = Site::open().await;
    let review = site.plan(&all()).await;
    let other = "dataset=demo-media&name=second&preset=general&share=&access:kim=read";
    let second = site.plan(other).await;
    assert_eq!(site.create(&second).await.0, StatusCode::OK);
    let (_, page) = site.create(&review).await;
    assert_eq!(reason(&page), "changed");
    assert!(!site.exists().await);
}

#[tokio::test]
async fn a_waiting_draft_is_never_applied_along() {
    let site = Site::open().await;
    let other = "dataset=demo-media/photos&read=*";
    site.save(other).await;
    let page = site.refused(&all()).await;
    assert!(page.contains("Other changes to shares wait in the draft."));
    // Permissions alone touch no share.
    let review = site.plan(&format!("{INBOX}&{ACCESS}")).await;
    assert!(review.contains("chown 0:0 "));
    site.post("/shares/discard", "").await;

    let review = site.plan(&all()).await;
    site.save(other).await;
    let (_, page) = site.create(&review).await;
    assert!(page.contains("Apply or discard them first. Nothing ran."));
    assert!(page.contains("Back to the form") && site.drafts().await);
    assert!(!site.exists().await);
}

#[tokio::test]
async fn what_cannot_be_shared_is_refused_before_the_creation() {
    let site = Site::open().await;
    for (form, why) in [
        ("share=Files", "account"),
        (
            "share=photos&access:alex=read",
            "already defines the share photos",
        ),
        ("write=10.0.0.300", "is not an address"),
        (
            "owner=4294967295&group=0&group_right=read&others_right=read",
            "cannot give a directory these permissions",
        ),
    ] {
        let page = site.refused(&format!("{INBOX}&{form}")).await;
        assert!(page.contains(why), "{form}: {page}");
    }
    let volume = "dataset=demo-media&name=disk&preset=vm&size=1G&volblocksize=";
    let page = site.refused(&format!("{volume}&{NFS}")).await;
    assert!(page.contains("Only a filesystem with a mountpoint"));
    for unknown in ["more=1", "user:1000=all", "access:alex=all", "group=0"] {
        site.refused(&format!("{INBOX}&{unknown}")).await;
    }

    // Zino's own share of this name would be replaced.
    let review = site.plan(&format!("{INBOX}&{SMB}&share=Files")).await;
    assert_eq!(site.create(&review).await.0, StatusCode::OK);
    let second = "dataset=demo-media&name=second&preset=general&share=files&access:kim=read";
    let page = site.refused(second).await;
    assert!(page.contains("Another share already has the name files."));
}

#[tokio::test]
async fn a_host_without_the_grant_for_shares_offers_none() {
    let lab = lab();
    let cookie = session(&lab.router).await;
    let uri = "/changes/create?dataset=tank/media";
    let (_, form) = text(&lab.router, uri, Some(&cookie)).await;
    assert!(form.contains("Preview creation") && !form.contains("Permissions and shares"));
    let form = format!("dataset=tank/media&name=films&preset=general&{NFS}");
    let (_, page) = post(&lab.router, "/changes/create", Some(&cookie), &form, None).await;
    assert!(page.contains("does not change shares"), "{page}");
    assert!(!page.contains(r#"name="plan""#));
}

#[tokio::test]
async fn a_new_share_takes_the_options_of_the_form_and_of_the_others() {
    let site = Site::open().await;
    let files = "dataset=demo-media/downloads&share=&name=files&access:alex=write&mac=on";
    assert_eq!(site.post("/shares/smb", files).await.0, StatusCode::OK);
    assert_eq!(site.apply(&site.review().await).await.0, StatusCode::OK);
    let review = site.plan(&format!("{INBOX}&share=&guests=read")).await;
    assert!(review.contains("Everyone in the network can read the files of inbox"));
    // Only the new share changes, and it has the options for Mac clients too.
    assert_eq!(review.matches("+    vfs objects = catia fruit").count(), 1);
    assert_eq!(site.create(&review).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_new_filesystem_does_not_inherit_what_only_its_parent_has() {
    for own in ["canmount=off", "setuid=off devices=off"] {
        let site = Site::open().await;
        assert!(
            site.nas.by_hand(&format!("set -- {own} demo-media")),
            "{own}"
        );
        let review = site.plan(&all()).await;
        let protects = "zfs set -- setuid=off devices=off demo-media/inbox";
        assert!(review.contains(protects), "{own}: {review}");
        let (status, page) = site.create(&review).await;
        assert_eq!(status, StatusCode::OK, "{own}: {page}");
    }
}

#[tokio::test]
async fn a_host_without_servers_offers_no_shares() {
    let site = Site::open().await;
    site.nas.trouble(Trouble {
        no_servers: true,
        ..Trouble::default()
    });
    let (_, form) = site.get("/changes/create?dataset=demo-media").await;
    assert!(form.contains("Preview creation") && !form.contains("Permissions and shares"));
}
