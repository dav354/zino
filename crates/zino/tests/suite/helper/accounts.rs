//! Changes to who can sign in over SMB.

use super::shares::{grants, host, send};
use super::*;
use zino_core::change::Passphrase;
use zino_core::share::{AccountAction, AccountPlan, SmbAccounts};
use zino_helper::{ShareOp, WithPassphrase};

const USERS: &str = "\
root:x:0:0::/root:/bin/sh
mail:x:8:8::/:/bin/sh
anna:x:1000:1000::/:/bin/sh
ben:x:1001:1001::/:/bin/sh
kim:x:1002:1002::/:/bin/sh
";

/// Anna can sign in, Ben is disabled and Kim has no entry. Someone else is left over.
fn samba() -> Fake {
    let root = host(&[]);
    root.set(Query::Users, common::ok(USERS.as_bytes()));
    for (name, enabled) in [("anna", true), ("ben", false), ("gone", true)] {
        let entry = (enabled, "before".into());
        let mut samba = root.samba.lock().unwrap();
        samba.accounts.insert(name.into(), entry);
    }
    root
}

fn users() -> Grants {
    grants().with_smb_users(true)
}

fn change(name: &str, uid: u32, action: AccountAction, before: Option<bool>) -> AccountPlan {
    AccountPlan {
        name: name.into(),
        uid,
        action,
        before,
    }
}

fn password(text: &str) -> Option<Passphrase> {
    let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
    Passphrase::from_hex(&hex)
}

fn op(plan: &AccountPlan, passphrase: Option<Passphrase>) -> ShareOp {
    ShareOp::SmbUser(WithPassphrase {
        plan: plan.clone(),
        passphrase,
    })
}

fn entry(root: &Fake, name: &str) -> Option<(bool, String)> {
    root.samba.lock().unwrap().accounts.get(name).cloned()
}

#[tokio::test]
async fn people_are_listed_with_what_samba_knows() {
    let root = samba();
    for (grants, read_only, changes) in [
        (users(), false, true),
        (users(), true, false),
        (grants(), false, false),
        (Grants::default().with_smb_users(true), false, true),
    ] {
        let answer = send(&root, &grants, read_only, ShareOp::SmbUsers).await;
        let known = SmbAccounts {
            entries: [("anna".into(), true), ("ben".into(), false)].into(),
            minimum: 10,
            changes,
        };
        assert_eq!(answer.payload, Payload::Accounts(known));
    }
    let answer = send(&root, &Grants::default(), false, ShareOp::SmbUsers).await;
    assert_eq!(answer.reason, Some(Reason::SmbUsersNotGranted));
    root.samba.lock().unwrap().main = "[global]\n\tserver role = member server\n".into();
    let answer = send(&root, &users(), false, ShareOp::SmbUsers).await;
    assert_eq!(answer.reason, Some(Reason::Unsupported));
}

#[tokio::test]
async fn each_action_changes_one_entry() {
    use AccountAction::*;
    let root = samba();
    let set = change("kim", 1002, SetPassword, None);
    let answer = send(&root, &users(), false, op(&set, password("long enough"))).await;
    assert_eq!((answer.reason, answer.payload), (None, Payload::None));
    assert_eq!(entry(&root, "kim"), Some((true, "long enough".into())));
    for (plan, left) in [
        (change("anna", 1000, Disable, Some(true)), Some(false)),
        (change("ben", 1001, Enable, Some(false)), Some(true)),
        (change("ben", 1001, Remove, Some(true)), None),
    ] {
        assert!(send(&root, &users(), false, op(&plan, None)).await.ok());
        assert_eq!(entry(&root, &plan.name).map(|(on, _)| on), left);
    }
    // No password is an argument, which every account on the host could read.
    let shown = format!("{:?}", root.commands());
    assert!(!shown.contains("long enough"), "{shown}");
}

#[tokio::test]
async fn an_unacceptable_request_runs_nothing() {
    use AccountAction::*;
    let kim = change("kim", 1002, SetPassword, None);
    let anna = change("anna", 1000, Disable, Some(true));
    let good = || password("long enough");
    for (plan, secret, grants, read_only, reason) in [
        (&kim, good(), grants(), false, Reason::SmbUsersNotGranted),
        (&kim, good(), users(), true, Reason::ReadOnly),
        (&kim, None, users(), false, Reason::BadRequest),
        (&kim, password(""), users(), false, Reason::BadRequest),
        // Enough for Zino, but not for the policy of this Samba.
        (
            &kim,
            password("too short"),
            users(),
            false,
            Reason::PasswordRefused,
        ),
        (&anna, good(), users(), false, Reason::BadRequest),
        (
            &change("root", 0, SetPassword, None),
            good(),
            users(),
            false,
            Reason::NoPerson,
        ),
        (
            &change("mail", 8, SetPassword, None),
            good(),
            users(),
            false,
            Reason::NoPerson,
        ),
        (
            &change("gone", 1000, Remove, Some(true)),
            None,
            users(),
            false,
            Reason::NoPerson,
        ),
        // Someone changed it after the review.
        (
            &change("ben", 1001, Disable, Some(true)),
            None,
            users(),
            false,
            Reason::Stale,
        ),
        (
            &change("kim", 1003, SetPassword, None),
            good(),
            users(),
            false,
            Reason::Stale,
        ),
    ] {
        let root = samba();
        let answer = send(&root, &grants, read_only, op(plan, secret)).await;
        assert_eq!(answer.reason, Some(reason), "{plan:?}");
        assert!(root.commands().is_empty(), "{plan:?}");
    }
}

#[tokio::test]
async fn a_failure_of_smbpasswd_is_reported() {
    let root = samba();
    root.samba.lock().unwrap().passwd = false;
    let plan = change("anna", 1000, AccountAction::Remove, Some(true));
    let answer = send(&root, &users(), false, op(&plan, None)).await;
    assert_eq!(answer.reason, Some(Reason::CommandFailed));
}
