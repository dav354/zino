//! Samba shares of the invented NAS, from the form to Apply.

use axum::http::StatusCode;

use super::Site;
use super::shares::{cells, difference};
use crate::common::router::reason;
use zino_core::acl::Acl;
use zino_core::share::OWN_SHARES;

const DOWNLOADS: &str = "dataset=demo-media/downloads";

impl Site {
    async fn save_smb(&self, form: &str) -> String {
        let (status, page) = self.post("/shares/smb", form).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(page.contains("Saved in the draft"), "{page}");
        page
    }

    fn own_shares(&self) -> Option<String> {
        self.nas.samba(|samba| samba.own.clone())
    }

    /// The row of a share on the page of all shares.
    async fn smb_row(&self, name: &str) -> Option<Vec<String>> {
        let (_, page) = self.get("/shares").await;
        let mut rows = page.split("<tr>").map(cells);
        rows.find(|row| row.get(2).is_some_and(|cell| cell == name))
    }
}

#[tokio::test]
async fn a_new_share_goes_through_form_draft_and_review() {
    let site = Site::open().await;
    let (_, page) = site.get("/datasets/demo-media/downloads?tab=sharing").await;
    assert!(page.contains(r#"href="/shares/smb?dataset=demo-media/downloads""#));
    let (status, form) = site.get(&format!("/shares/smb?{DOWNLOADS}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(form.contains(r#"value="downloads""#));
    for offered in ["access:alex", "access:kim", "access:@family"] {
        assert!(form.contains(&format!(r#"name="{offered}""#)), "{offered}");
    }
    for hidden in [
        "access:root",
        "access:nobody",
        "access:@alex",
        "access:@root",
    ] {
        assert!(!form.contains(hidden), "{hidden}");
    }

    let fields = format!(
        "{DOWNLOADS}&share=&name=+Files+&access:alex=write&access:kim=none&access:@family=read"
    );
    let (_, text) = site.post("/shares/smb/text", &fields).await;
    assert!(text.contains("[Files]\n") && text.contains("write list = alex"));
    let (_, nobody) = site
        .post(
            "/shares/smb/text",
            &format!("{DOWNLOADS}&share=&name=Files"),
        )
        .await;
    assert!(!nobody.contains("[Files]"));
    let saved = site.save_smb(&fields).await;
    assert!(saved.contains("One change waits"));
    assert_eq!(site.own_shares(), None);
    // The form shows what waits.
    let (_, form) = site.get(&format!("/shares/smb?{DOWNLOADS}")).await;
    assert!(form.contains(r#"value="Files""#));
    // Under a new name it is still one share.
    assert!(form.contains(r#"name="share" value="Files""#), "{form}");
    let renamed = format!("{DOWNLOADS}&share=Files&name=Films&access:kim=read");
    let renamed = site.save_smb(&renamed).await;
    assert!(renamed.contains("One change waits"), "{renamed}");
    let taken = "dataset=demo-media/exchange&share=&name=films&access:kim=read";
    let (status, page) = site.post("/shares/smb", taken).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("Another share already has the name films."));
    site.save_smb(&fields.replace("share=&", "share=Films&"))
        .await;
    let (_, other) = site.get("/shares/smb?dataset=demo-media/exchange").await;
    assert!(other.contains(r#"value="exchange""#), "{other}");

    let review = site.review().await;
    assert!(review.contains(OWN_SHARES) && !review.contains("exportfs"));
    assert!(review.contains("smbcontrol smbd reload-config"));
    assert_eq!(difference(&review)[0], "+ [Files]");
    assert!(review.contains("alex may write to the share Files, but the permissions of /srv/media/downloads do not allow it"));
    assert!(!review.contains("@family may"), "everyone may read it");
    let (status, done) = site.apply(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(!site.drafts().await);
    let row = site.smb_row("Files").await.unwrap();
    assert_eq!(row[1], "SMB");
    let taken = taken.replace("films", "files");
    let (status, _) = site.post("/shares/smb", &taken).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        row[4..7],
        ["@family (read), alex (write)", "Zino", "Active"]
    );
}

#[tokio::test]
async fn an_acl_counts_for_a_share() {
    let site = Site::open().await;
    let acl = |alex| Acl {
        group: 5,
        mask: Some(5),
        users: [(1000, alex)].into(),
        ..Acl::default()
    };
    site.save_smb(&format!("{DOWNLOADS}&share=&name=files&access:alex=read"))
        .await;
    for (alex, hindered) in [(5, false), (4, true)] {
        site.nas.set_acl("demo-media/downloads", acl(alex));
        let review = site.review().await;
        assert_eq!(review.contains("do not allow it"), hindered, "{alex}");
    }
}

#[tokio::test]
async fn the_sharing_tab_shows_who_may_use_the_files() {
    let site = Site::open().await;
    let permissions = async || {
        let (_, page) = site.get("/datasets/demo-media/downloads?tab=sharing").await;
        let table = page.split(r#"data-section="permissions""#).nth(1).unwrap();
        let rows = table.split("</table>").next().unwrap().split("<tr>");
        rows.skip(2)
            .map(|row| {
                cells(row)
                    .join(": ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
    };
    let plain = [
        "Owner root (0): read and write",
        "Group root (0): read",
        "Everyone else: read",
    ];
    assert_eq!(permissions().await, plain);
    let acl = Acl {
        group: 0,
        mask: Some(5),
        users: [(1000, 7), (4711, 4)].into(),
        groups: [(1100, 5)].into(),
    };
    site.nas.set_acl("demo-media/downloads", acl);
    let named = [
        "Owner root (0): read and write",
        "alex (1000): read limited by the ACL mask",
        "4711: r--",
        "Group root (0): no access",
        "Group family (1100): read",
        "Everyone else: read",
    ];
    assert_eq!(permissions().await, named);
}

#[tokio::test]
async fn a_changed_share_names_who_loses_the_connection() {
    let site = Site::open().await;
    site.save_smb(&format!(
        "{DOWNLOADS}&share=&name=downloads&access:kim=read"
    ))
    .await;
    let review = site.review().await;
    assert!(!review.contains("Disconnects"), "nobody can use it yet");
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);

    let (_, page) = site.get("/shares").await;
    assert!(
        page.contains("/shares/smb?dataset=demo-media/downloads&#38;share=downloads"),
        "{page}"
    );
    // The form shows what is saved.
    let saved = site
        .get(&format!("/shares/smb?{DOWNLOADS}&share=downloads"))
        .await;
    assert!(
        saved.1.contains(r#"<option value="read" selected>"#),
        "{}",
        saved.1
    );
    // The same again leaves nothing to do.
    let same = format!("{DOWNLOADS}&share=downloads&name=downloads&access:kim=read");
    assert!(site.save_smb(&same).await.contains("so the draft is empty"));

    let renamed = format!("{DOWNLOADS}&share=downloads&name=Files&access:kim=read");
    assert!(site.save_smb(&renamed).await.contains("2 changes wait"));
    let review = site.review().await;
    assert_eq!(review.matches("Disconnects").count(), 1);
    assert!(review.contains("Disconnects 10.20.0.15 from downloads."));
    assert!(review.contains("smbcontrol smbd close-share downloads"));
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    assert!(site.smb_row("downloads").await.is_none());

    let (status, _) = site.post("/shares/smb/remove", "share=Files").await;
    assert_eq!(status, StatusCode::OK);
    let review = site.review().await;
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    assert!(site.smb_row("Files").await.is_none());
    site.nas
        .samba(|samba| assert_eq!(samba.closed, ["downloads", "Files"]));
}

#[tokio::test]
async fn both_servers_change_in_turn_and_the_first_failure_ends_it() {
    let smb = format!("{DOWNLOADS}&share=&name=downloads&access:kim=read");
    let nfs = format!("{DOWNLOADS}&read=10.20.0.0/24");
    let site = Site::open().await;
    site.save_smb(&smb).await;
    site.save(&nfs).await;
    let review = site.review().await;
    assert_eq!(review.matches("<pre data-difference>").count(), 2);
    site.nas.samba(|samba| samba.rejects = Some("[downloads]"));
    let (status, page) = site.apply(&review).await;
    assert_ne!(status, StatusCode::OK);
    assert_eq!(reason(&page), "shares_refused");
    assert!(
        page.contains("SMB shares failed") && page.contains("Not tried: NFS exports."),
        "{page}"
    );
    assert!(site.save(&nfs).await.contains("2 changes wait"));

    site.nas.samba(|samba| samba.rejects = None);
    site.nas
        .exports(|server| server.skips.push("10.20.0.0/24".into()));
    let (_, page) = site.apply(&site.review().await).await;
    assert_eq!(reason(&page), "export_refused");
    assert!(page.contains("Changed: SMB shares.") && page.contains("NFS exports failed"));
    assert!(page.contains("/srv/media/downloads for 10.20.0.0/24"));
    assert!(site.smb_row("downloads").await.is_some());
    // Only the failed part still waits.
    assert!(site.save(&nfs).await.contains("One change waits"));
}

#[tokio::test]
async fn a_share_that_cannot_work_is_refused_in_the_form() {
    let site = Site::open().await;
    for (fields, why) in [
        (
            "name=photos&access:kim=read",
            "Another Samba file already defines",
        ),
        ("name=global&access:kim=read", "Samba itself uses the name"),
        ("name=files", "Choose at least one account or group."),
    ] {
        let form = format!("{DOWNLOADS}&share=&{fields}");
        let (status, page) = site.post("/shares/smb", &form).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{fields}");
        assert!(page.contains(why) && page.contains("<form"), "{page}");
    }
    for fields in [
        "name=files&access:kim=all",
        "name=files&kim=read",
        "access:kim=read",
    ] {
        let form = format!("{DOWNLOADS}&share=&{fields}");
        let (status, page) = site.post("/shares/smb", &form).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{fields}");
        assert!(!page.contains("<form"), "{fields}");
    }
    assert!(!site.drafts().await);

    site.nas.samba(|samba| samba.main = "[global]\n".into());
    let (status, page) = site.get(&format!("/shares/smb?{DOWNLOADS}")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page.contains("sudo tee -a /etc/samba/smb.conf"), "{page}");
    // Exports need nothing from Samba.
    site.save(&format!("{DOWNLOADS}&read=*")).await;
}
