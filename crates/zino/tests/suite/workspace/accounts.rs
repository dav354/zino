//! SMB accounts of the invented NAS, from the list to Apply.

use axum::http::StatusCode;

use super::Site;
use super::shares::cells;
use crate::common::router::{plan_id, reason};

impl Site {
    /// Account and state of each row.
    async fn accounts(&self) -> Vec<(String, String)> {
        let (_, page) = self.get("/shares").await;
        let table = page.split(r#"data-section="smb-accounts""#).nth(1).unwrap();
        let table = table.split("</table>").next().unwrap();
        let rows = table.split("<tr>").skip(2).map(cells);
        rows.map(|row| (row[0].clone(), row[1].clone())).collect()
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
    let (_, page) = site.get("/shares").await;
    assert!(page.contains("Samba does not keep these passwords on this host"));
    assert!(!page.contains("Set password"));
}
