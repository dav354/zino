//! Samba shares of the invented NAS, from the form to Apply.

use axum::http::StatusCode;

use super::Site;
use super::between;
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
        rows.find(|row| row.get(1).is_some_and(|cell| cell == name))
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
    assert!(review.contains("Owner and permissions of demo-media/downloads"));
    let (status, done) = site.apply(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(!site.drafts().await);
    let row = site.smb_row("Files").await.unwrap();
    let taken = taken.replace("films", "files");
    let (status, _) = site.post("/shares/smb", &taken).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        row[3..6],
        ["@family (read), alex (write)", "Zino", "Active"]
    );
}

/// What the NAS says about the top directory.
async fn top(site: &Site) -> String {
    let (_, form) = site.get(&format!("/shares/directory?{DOWNLOADS}")).await;
    between(&form, "<p>Now: ", "</p>").to_owned()
}

#[tokio::test]
async fn a_share_brings_the_permission_that_it_needs() {
    let site = Site::open().await;
    let fields =
        format!("{DOWNLOADS}&share=&name=files&access:alex=write&access:@family=read&grant=on");
    let new = "/changes/create?dataset=demo-media&share=inbox";
    for form in [&format!("/shares/smb?{DOWNLOADS}"), new] {
        let (_, form) = site.get(form).await;
        assert!(between(&form, r#"name="grant""#, "/>").contains("checked"));
    }
    let (_, text) = site.post("/shares/smb/text", &fields).await;
    assert!(
        text.contains("[files]") && text.contains("setfacl --set u::rwx,u:1000:rwx,"),
        "{text}"
    );
    site.save_smb(&fields).await;
    let review = site.review().await;
    let before = top(&site).await;
    for line in [
        "Permissions of /srv/media/downloads now: owner root (0), group root (0), mode 0755.",
        "Permissions of /srv/media/downloads then: owner root (0), group root (0), mode 0775, the group: read, alex (1000): read and write.",
        "Files that are there keep their permissions.",
        "ACLs begin to count in demo-media/downloads.",
        "setfacl --set",
        "Edit the permissions of demo-media/downloads",
    ] {
        assert!(review.contains(line), "{line}: {review}");
    }
    assert!(!review.contains("do not allow it"), "{review}");
    // The form for them starts with the proposal.
    let edit = format!("/shares/directory?proposed=on&{DOWNLOADS}");
    let (_, form) = site.get(&edit).await;
    let entry = between(&form, r#"name="user:1000""#, "</select>");
    assert!(
        entry.contains(r#"<option value="write" selected>"#),
        "{entry}"
    );

    let (status, done) = site.apply(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_ne!(top(&site).await, before);
    assert!(done.contains("SMB share files added."));
    assert!(
        done.contains("Files that were there keep theirs.")
            && done.contains("/changes/permissions?dataset=demo-media/downloads")
    );
    assert!(
        done.contains("smb://") && !done.contains("Warning:"),
        "{done}"
    );
    assert!(!site.drafts().await);
    // Nothing is missing now, so the same share brings no change.
    let same = fields.replace("share=&", "share=files&");
    assert!(site.save_smb(&same).await.contains("so the draft is empty"));
}

#[tokio::test]
async fn a_missing_permission_is_a_warning_with_a_link() {
    let site = Site::open().await;
    let fields = format!("{DOWNLOADS}&share=&name=files&access:alex=write");
    let lack = "alex may write to the share files, but the permissions of /srv/media/downloads do not allow it.";
    let link = "/shares/directory?dataset=demo-media/downloads";
    // Someone did not want the proposal.
    site.save_smb(&fields).await;
    let review = site.review().await;
    let (_, done) = site.apply(&review).await;
    let (_, tab) = site.get("/datasets/demo-media/downloads?tab=sharing").await;
    for page in [&review, &done, &tab] {
        let warning = page
            .split("Warning:")
            .nth(1)
            .unwrap_or_else(|| panic!("{page}"));
        assert!(warning.contains(lack) && warning.contains(link), "{page}");
    }
    // The helper refuses the directory: the share stays, and the result says what is missing.
    let again = fields.replace("share=&", "share=files&") + "&access:kim=read&grant=on";
    site.save_smb(&again).await;
    site.fail("set -- acltype=posix");
    let (status, done) = site.apply(&site.review().await).await;
    assert_ne!(status, StatusCode::OK, "{done}");
    assert!(done.contains("Changed: SMB shares."), "{done}");
    let warning = done.split("Warning:").nth(1).unwrap();
    assert!(warning.contains(lack) && warning.contains(link), "{done}");
    assert!(!site.drafts().await);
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
        "4711: read, not enter",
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
    let smb = format!("{DOWNLOADS}&share=&name=downloads&access:kim=read&guests=read");
    let nfs = format!("{DOWNLOADS}&read=10.20.0.0/24&trust_root=on");
    let site = Site::open().await;
    site.save_smb(&smb).await;
    site.save(&nfs).await;
    let review = site.review().await;
    assert_eq!(review.matches("<pre data-difference>").count(), 2);
    for risk in [
        "everyone in the network can read files.",
        "Root on a client can",
    ] {
        assert!(review.contains(risk), "{risk}: {review}");
    }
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
    assert!(
        page.contains("as root: echo") && !page.contains("sudo"),
        "{page}"
    );
    // Exports need nothing from Samba.
    site.save(&format!("{DOWNLOADS}&read=*")).await;
}

#[tokio::test]
async fn guests_versions_and_mac_clients_come_with_their_consequences() {
    const VAULT: &str = "dataset=demo-media/vault";
    let site = Site::open().await;
    site.save_smb(&format!("{DOWNLOADS}&share=&name=files&access:alex=write"))
        .await;
    let review = site.review().await;
    for line in ["without a password", "deleted since", "refuses", "avahi"] {
        assert!(!review.contains(line), "{line}");
    }
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);

    let (_, form) = site.get(&format!("/shares/smb?{VAULT}")).await;
    let pattern = "utc:daily-%Y-%m-%d";
    assert!(
        form.contains(&format!(r#"<option value="{pattern}">"#)),
        "{form}"
    );
    assert!(form.contains("daily-%Y-%m-%d, 7 of 7 snapshots"));
    assert!(form.contains("Every reader then also sees deleted files."));
    assert!(!form.contains("do not open"));
    let (_, library) = site.get("/shares/smb?dataset=demo-media/library").await;
    assert!(library.contains(" Files in ") && library.contains(" do not open."));
    assert!(!form.contains("never appear"));
    let (_, form) = site
        .get("/shares/smb?dataset=demo-media/projects/zino")
        .await;
    assert!(form.contains("Without a time in their name, 2 never appear."));

    let all = format!(
        "{VAULT}&share=&name=vault&access:kim=write&access:alex=read&guests=read&versions=utc:daily-%25Y-%25m-%25d&mac=on&time_machine=500"
    );
    let (_, text) = site.post("/shares/smb/text", &all).await;
    for line in [
        "guest ok = yes",
        "shadow:format = daily-%Y-%m-%d",
        "max size = 500G",
    ] {
        assert!(text.contains(line), "{line}");
    }
    // The other share follows, because macOS does not take a mix.
    assert!(site.save_smb(&all).await.contains("2 changes wait"));
    let (_, form) = site.get(&format!("/shares/smb?{VAULT}")).await;
    for shown in [
        r#"<option value="read" selected>"#,
        &format!(r#"<option value="{pattern}" selected>"#),
        r#"value="500""#,
        "checked",
    ] {
        assert!(form.contains(shown), "{shown}: {form}");
    }
    let review = site.review().await;
    for line in [
        "Without a password, everyone in the network can read files.",
        "Everyone in the network can read the files of vault without a password.",
        "Everyone who can read vault also sees former versions of its files, and files deleted since.",
        "Samba still refuses guests: [global] in smb.conf needs map to guest = Bad User.",
        "lack its options: photos, music, private.",
        "because avahi-daemon is not running.",
        "+    vfs objects = catia fruit streams_xattr",
        "+    vfs objects = shadow_copy2 catia fruit streams_xattr",
    ] {
        assert!(review.contains(line), "{line}: {review}");
    }
    for line in ["modules of [global]", "Guests may", "do not open"] {
        assert!(!review.contains(line), "{line}");
    }
    let (status, done) = site.apply(&review).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let row = site.smb_row("vault").await.unwrap();
    assert_eq!(
        row[3],
        "guests (read), all SMB accounts (read), kim (write)"
    );
    // The pattern in use is among those found, so it is offered once.
    let (_, form) = site.get(&format!("/shares/smb?{VAULT}&share=vault")).await;
    assert_eq!(form.matches(" of 7 snapshots").count(), 1, "{form}");

    // Without the options a Time Machine target would be left alone.
    let off = format!("{DOWNLOADS}&share=files&name=files&access:alex=write");
    let (status, page) = site.post("/shares/smb", &off).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(page.contains("vault is a Time Machine target"), "{page}");
    // One that ends takes nothing with it.
    let end = site.post("/shares/smb/remove", "share=vault").await;
    assert_eq!(end.0, StatusCode::OK);
    assert!(site.save_smb(&off).await.contains("2 changes wait"));
    let review = site.review().await;
    assert!(!review.contains("lack its options"));
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
    assert!(!site.own_shares().unwrap().contains("fruit"));
}

#[tokio::test]
async fn wrong_options_are_explained_in_the_form() {
    let site = Site::open().await;
    site.nas.samba(|samba| {
        let global = "\tmap to guest = Bad User\n\tvfs objects = full_audit\n";
        samba.main = samba
            .main
            .replacen("[global]\n", &format!("[global]\n{global}"), 1);
    });
    site.nas.exports(|server| server.files.avahi_runs = true);
    let base = format!("{DOWNLOADS}&share=&name=files&access:alex=write");
    for (more, why) in [
        ("&mac=on&time_machine=0", "whole number of GiB"),
        ("&mac=on&time_machine=1.5", "whole number of GiB"),
        ("&time_machine=5", "needs the options for Mac clients"),
        (
            "&versions=utc:auto",
            "no pattern for the names of snapshots",
        ),
    ] {
        let (status, page) = site.post("/shares/smb", &format!("{base}{more}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{more}");
        assert!(page.contains(why), "{more}: {page}");
    }
    for unknown in ["&mac=yes", "&versions=auto", "&guests=all", "&other=1"] {
        let (status, _) = site.post("/shares/smb", &format!("{base}{unknown}")).await;
        assert!(status.is_client_error(), "{unknown}");
    }
    // Nobody has to be named if guests may come.
    site.save_smb(&format!(
        "{DOWNLOADS}&share=&name=open&guests=write&mac=on&time_machine="
    ))
    .await;
    let review = site.review().await;
    for line in [
        "everyone in the network can change files.",
        "read and change the files of open without a password",
        "Guests may write to the share open, but the permissions of /srv/media/downloads",
        "no longer use the modules of [global]: full_audit.",
    ] {
        assert!(review.contains(line), "{line}: {review}");
    }
    for line in ["still refuses guests", "avahi"] {
        assert!(!review.contains(line), "{line}");
    }
}

#[tokio::test]
async fn a_share_joins_a_draft_that_switches_the_options_for_mac_clients() {
    let site = Site::open().await;
    let files = format!("{DOWNLOADS}&share=&name=files&access:alex=write");
    site.save_smb(&files).await;
    site.apply(&site.review().await).await;
    let files = files.replace("share=&", "share=files&") + "&mac=on";
    let new = "/shares/smb?dataset=demo-media/vault";
    let mac = |form: &str| between(form, r#"name="mac""#, "/>").contains("checked");
    assert!(!mac(&site.get(new).await.1));
    assert!(site.save_smb(&files).await.contains("One change waits"));
    assert!(mac(&site.get(new).await.1));
    let more = "dataset=demo-media/vault&share=&name=vault&access:kim=read&mac=on";
    assert!(site.save_smb(more).await.contains("2 changes wait"));
    let review = site.review().await;
    assert_eq!(review.matches("+    vfs objects = catia fruit").count(), 2);
    assert_eq!(site.apply(&review).await.0, StatusCode::OK);
}

#[tokio::test]
async fn former_versions_do_not_reach_into_other_filesystems() {
    let site = Site::open().await;
    let share = "dataset=demo-media/library&share=&name=books&access:kim=read";
    site.save_smb(share).await;
    let warns = |review: String| review.contains("Former versions of files in demo-media/library/");
    assert!(!warns(site.review().await));
    let share = share.replace("share=&", "share=books&") + "&versions=utc:daily-%25Y-%25m-%25d";
    site.save_smb(&share).await;
    assert!(warns(site.review().await));
}
