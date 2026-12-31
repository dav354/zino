//! Accounts and groups of the invented NAS, from the list to Apply.

use axum::http::StatusCode;

use super::shares::cells;
use super::{Site, lab};
use crate::common::nas::Trouble;
use crate::common::router::{plan_id, reason, session, text};

impl Site {
    /// Account and state of each row.
    async fn accounts(&self) -> Vec<(String, String)> {
        let rows = self.table("accounts").await.into_iter();
        rows.map(|row| (row[0].clone(), row[3].clone())).collect()
    }

    async fn table(&self, section: &str) -> Vec<Vec<String>> {
        let (_, page) = self.get("/accounts").await;
        let start = format!(r#"data-section="{section}""#);
        let table = page.split(&start).nth(1).unwrap();
        let table = table.split("</table>").next().unwrap();
        table.split("<tr>").skip(2).map(cells).collect()
    }

    async fn change(&self, fields: &str) -> (StatusCode, String) {
        self.post("/accounts/change", fields).await
    }

    async fn account(&self, name: &str, action: &str) -> (StatusCode, String) {
        let form = format!("name={name}&action={action}");
        self.post("/shares/account", &form).await
    }

    async fn apply_password(&self, review: &str, fields: &str) -> (StatusCode, String) {
        let form = format!("plan={}{fields}", plan_id(review));
        self.post("/shares/apply", &form).await
    }

    fn entry(&self, name: &str) -> Option<(bool, String)> {
        self.nas.samba(|samba| samba.accounts.get(name).cloned())
    }
}

#[tokio::test]
async fn a_password_is_asked_for_with_apply_and_never_shown() {
    let site = Site::open().await;
    let row = |name: &str, state: &str| (name.to_owned(), state.to_owned());
    let before = [row("alex", "Active"), row("kim", "Disabled")];
    assert_eq!(site.accounts().await, before);

    let (status, review) = site.account("kim", "set_password").await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert!(review.contains("kim can sign in again, with the new password."));
    assert!(review.contains("/usr/bin/smbpasswd -a kim"));
    assert!(
        review.contains("<span>Repeat password</span>") && review.contains(r#"minlength="10""#)
    );
    let secret = "correct+horse";
    let fields = format!("&passphrase={secret}&repeat_passphrase={secret}");
    let (status, done) = site.apply_password(&review, &fields).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done.contains("kim can sign in over SMB."));
    assert_eq!(site.entry("kim"), Some((true, "correct horse".into())));
    assert_eq!(site.accounts().await[1], row("kim", "Active"));
    let (_, history) = site.get("/history").await;
    assert!(history.contains("Set SMB password"), "{history}");
    assert!(!history.contains("correct") && !done.contains("correct"));
}

#[tokio::test]
async fn a_synced_password_opens_no_account_that_can_become_root() {
    let site = Site::open().await;
    let sync = |value: &str| {
        let line = format!("[global]\n\tunix password sync = {value}\n");
        site.nas.samba(|samba| {
            let (_, rest) = samba.main.split_once("[global]\n").unwrap();
            let rest = rest.trim_start_matches("\tunix password sync = Yes\n");
            samba.main = line + rest;
        });
    };
    let set_password = "Set SMB password of ";
    let (_, review) = site.account("kim", "enable").await;
    for name in ["alex", "kim"] {
        site.nas
            .change_people("/usr/bin/gpasswd", &["-a", name, "sudo"]);
    }
    let (_, page) = site.get("/accounts").await;
    assert_eq!(page.matches(set_password).count(), 2);

    sync("Yes");
    let (_, page) = site.get("/accounts").await;
    assert!(page.contains("the SMB password of alex, kim."), "{page}");
    assert!(page.contains("unix password sync = no"));
    assert!(!page.contains(set_password) && !page.contains(r#"value="enable""#));
    assert!(page.contains(r#"value="disable""#) && page.contains(r#"value="remove""#));
    for (name, action) in [("alex", "set_password"), ("kim", "enable")] {
        let (status, page) = site.account(name, action).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(reason(&page), "password_sync");
        assert!(page.contains("unix password sync = no") && !page.contains(r#"type="password""#));
    }
    let (_, page) = site.apply(&review).await;
    assert_eq!(reason(&page), "changed");
    assert_eq!(site.entry("kim").map(|(on, _)| on), Some(false));

    site.nas
        .change_people("/usr/bin/gpasswd", &["-d", "kim", "sudo"]);
    let (_, page) = site.get("/accounts").await;
    assert!(page.contains("Set SMB password of kim") && page.contains("the SMB password of alex."));
    sync("No");
    let (_, page) = site.get("/accounts").await;
    assert!(!page.contains("Zino neither sets"));
    assert_eq!(page.matches(set_password).count(), 2);
}

#[tokio::test]
async fn an_unusable_password_changes_nothing() {
    let site = Site::open().await;
    for (fields, code) in [
        ("", "passphrase_invalid"),
        ("&passphrase=&repeat_passphrase=", "passphrase_invalid"),
        (
            "&passphrase=too+short&repeat_passphrase=too+short",
            "passphrase_invalid",
        ),
        (
            "&passphrase=long+enough&repeat_passphrase=long+enouhg",
            "passphrase_mismatch",
        ),
    ] {
        let (_, review) = site.account("kim", "set_password").await;
        let (status, page) = site.apply_password(&review, fields).await;
        assert_ne!(status, StatusCode::OK);
        assert_eq!(reason(&page), code);
        assert!(page.contains("password") && !page.contains("passphrase "));
    }
    for extra in ["&passphrase=long+enough", "&repeat_passphrase=long+enough"] {
        let (_, review) = site.account("alex", "disable").await;
        let (_, page) = site.apply_password(&review, extra).await;
        assert_eq!(reason(&page), "passphrase_unexpected");
    }
    let entry = |on| Some((on, "their secret".into()));
    assert_eq!(
        (site.entry("alex"), site.entry("kim")),
        (entry(true), entry(false))
    );
}

#[tokio::test]
async fn accounts_are_disabled_enabled_and_removed() {
    let site = Site::open().await;
    for (name, action, said, left) in [
        ("alex", "disable", "Samba keeps the password.", Some(false)),
        ("alex", "enable", "with the same password.", Some(true)),
        ("kim", "remove", "Samba forgets the password.", None),
    ] {
        let (_, review) = site.account(name, action).await;
        assert!(review.contains(said), "{review}");
        assert!(!review.contains(r#"type="password""#));
        let (status, page) = site.apply(&review).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(site.entry(name).map(|(on, _)| on), left);
    }
    assert_eq!(site.accounts().await[1].1, "No password");
    for (name, action, code) in [
        ("alex", "enable", "conflict"),
        ("kim", "remove", "conflict"),
        ("root", "set_password", "invalid"),
        ("nobody", "set_password", "invalid"),
        ("eve", "set_password", "invalid"),
    ] {
        let (status, page) = site.account(name, action).await;
        assert_ne!(status, StatusCode::OK);
        assert_eq!(reason(&page), code, "{name} {action}");
    }
    // Someone else was faster. Removing would still work, but is not what was reviewed.
    let (_, review) = site.account("alex", "remove").await;
    site.nas
        .samba(|samba| samba.accounts.get_mut("alex").unwrap().0 = false);
    let (_, page) = site.apply(&review).await;
    assert_eq!(reason(&page), "changed");
    assert_eq!(site.entry("alex").map(|(on, _)| on), Some(false));
    let (_, review) = site.account("alex", "enable").await;
    site.nas.samba(|samba| samba.accounts.clear());
    let (_, page) = site.apply(&review).await;
    assert_eq!(reason(&page), "changed");
}

#[tokio::test]
async fn a_share_names_accounts_that_cannot_sign_in_yet() {
    let site = Site::open().await;
    let fields = "dataset=demo-media/downloads&share=&name=files&access:kim=read&access:alex=read&access:@family=read";
    let (status, _) = site.post("/shares/smb", fields).await;
    assert_eq!(status, StatusCode::OK);
    let review = site.review().await;
    assert!(review.contains("kim cannot use files yet"));
    assert!(!review.contains("alex cannot use") && !review.contains("family cannot use"));
}

#[tokio::test]
async fn passwords_of_another_server_are_left_alone() {
    let site = Site::open().await;
    site.nas.samba(|samba| {
        samba.main = samba.main.replace("standalone server", "member server");
    });
    let (_, page) = site.get("/accounts").await;
    assert!(page.contains("Samba does not keep these passwords on this host"));
    assert!(!page.contains("Set password"));
}

#[tokio::test]
async fn an_account_and_a_group_are_created_and_joined() {
    let site = Site::open().await;
    let groups = site.table("groups").await;
    // The groups of single accounts say nothing new.
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0][..3], ["family", "1100", "alex, kim"]);
    assert_eq!(
        site.table("accounts").await[0][..3],
        ["alex", "1000", "family"]
    );

    for (fields, lines, said) in [
        (
            "action=create_account&name=eve",
            [
                "/usr/sbin/useradd -M -s /usr/sbin/nologin -U eve",
                "cannot sign in to this host",
            ],
            "eve exists.",
        ),
        (
            "action=create_group&name=team",
            ["/usr/sbin/groupadd team", "team has no members yet."],
            "team exists.",
        ),
        (
            "action=join&group=team&name=eve",
            [
                "/usr/bin/gpasswd -a eve team",
                "eve gets every access that team has.",
            ],
            "eve is in team.",
        ),
        (
            "action=leave&group=family&name=kim",
            [
                "/usr/bin/gpasswd -d kim family",
                "kim loses the access that only family gives.",
            ],
            "kim is no longer in family.",
        ),
    ] {
        let (status, review) = site.change(fields).await;
        assert_eq!(status, StatusCode::OK, "{review}");
        for line in lines {
            assert!(review.contains(line), "{line}: {review}");
        }
        let (status, done) = site.apply(&review).await;
        assert_eq!(status, StatusCode::OK, "{done}");
        assert!(done.contains(said), "{done}");
        assert!(
            done.contains(r#"href="/accounts" aria-current="page""#),
            "{done}"
        );
    }
    let names = |rows: Vec<Vec<String>>, column: usize| -> Vec<_> {
        let rows = rows.into_iter();
        rows.map(|row| (row[0].clone(), row[column].clone()))
            .collect()
    };
    let row = |name: &str, other: &str| (name.to_owned(), other.to_owned());
    assert_eq!(
        names(site.table("groups").await, 2),
        [row("family", "alex"), row("team", "eve")]
    );
    assert_eq!(
        names(site.table("accounts").await, 2),
        [row("alex", "family"), row("kim", ""), row("eve", "team")]
    );
    let (_, history) = site.get("/history").await;
    assert!(history.contains("Create account") && history.contains("Remove group member"));
}

#[tokio::test]
async fn a_refused_change_leads_back_to_its_form() {
    let site = Site::open().await;
    let (_, form) = site.get("/accounts/change?action=join&group=family").await;
    // Everyone is in it already.
    assert!(form.contains("Add a member to family") && !form.contains("<option"));
    for (fields, code, words) in [
        ("action=create_account&name=Eve", "invalid", "lowercase"),
        ("action=create_group&name=kim", "conflict", "in use already"),
        (
            "action=create_group&name=admin",
            "invalid",
            "stand for root",
        ),
        (
            "action=join&group=nogroup&name=kim",
            "invalid",
            "stand for root",
        ),
        (
            "action=join&group=family&name=kim",
            "conflict",
            "already like",
        ),
        (
            "action=leave&group=family&name=eve",
            "invalid",
            "Only accounts",
        ),
    ] {
        let before = site.nas.people();
        let (status, page) = site.change(fields).await;
        assert!(status.is_client_error(), "{fields}");
        assert_eq!(reason(&page), code, "{fields}");
        assert!(page.contains(words), "{page}");
        let form = page.contains(r#"action="/accounts/change""#);
        assert_eq!(form, !fields.contains("leave"), "{fields}");
        assert_eq!(site.nas.people(), before);
    }

    let (_, form) = site.get("/accounts/change?action=create_account").await;
    assert!(form.contains("no login or password for this host"));

    site.nas.trouble(Trouble {
        commands: vec!["/usr/sbin/groupadd".into()],
        ..Trouble::default()
    });
    let (_, review) = site.change("action=create_group&name=team").await;
    let (_, page) = site.apply(&review).await;
    assert_eq!(reason(&page), "command_failed");
    assert!(page.contains("Check its accounts and groups"), "{page}");
    site.nas.trouble(Trouble::default());

    // Someone else was faster.
    let (_, review) = site.change("action=create_group&name=team").await;
    site.nas.change_people("/usr/sbin/groupadd", &["team"]);
    let (_, page) = site.apply(&review).await;
    assert_eq!(reason(&page), "changed");
    let (_, review) = site.change("action=leave&group=family&name=kim").await;
    site.nas
        .change_people("/usr/bin/gpasswd", &["-d", "kim", "family"]);
    let (_, page) = site.apply(&review).await;
    assert_eq!(reason(&page), "changed");
}

#[tokio::test]
async fn the_page_says_what_the_helper_does_not_do() {
    let site = Site::open().await;
    let (_, page) = site.get("/accounts").await;
    assert!(page.contains(r#"href="/accounts" aria-current="page""#));
    assert!(page.contains("Create account"));
    assert!(!page.contains("--accounts") && !page.contains("--smb-users"));
    let (_, page) = site.get("/shares").await;
    assert!(page.contains(r#"href="/accounts" aria-current="false""#));

    // This helper changes only datasets.
    let lab = lab();
    let cookie = session(&lab.router).await;
    let (_, page) = text(&lab.router, "/accounts", Some(&cookie)).await;
    assert!(
        page.contains("Start it again with <code>--accounts</code> after <code>--shares</code>"),
        "{page}"
    );
    assert!(!page.contains("Create account"));
    let form = "/accounts/change?action=create_group";
    let (_, page) = text(&lab.router, form, Some(&cookie)).await;
    assert_eq!(reason(&page), "people_not_granted");
}
