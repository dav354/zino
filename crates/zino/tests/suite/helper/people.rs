//! Changes to the accounts and groups of the host (ADR 0047).

use super::shares::{grants, host, send};
use super::*;
use zino_core::accounts::{PeopleAction, PeoplePlan};
use zino_helper::ShareOp;

const USERS: &str = "\
root:x:0:0::/root:/bin/sh
mail:x:8:8::/:/bin/sh
anna:x:1000:1000::/:/bin/sh
ben:x:1001:1001::/:/bin/sh
";
const GROUPS: &str = "\
root:x:0:
sudo:x:27:
anna:x:1000:
ben:x:1001:
family:x:1100:anna
docker:x:1200:
";

fn people() -> Fake {
    let root = host(&[]);
    root.set(Query::Users, common::ok(USERS.as_bytes()));
    root.set(Query::Groups, common::ok(GROUPS.as_bytes()));
    root
}

fn allowed() -> Grants {
    grants().with_people(true)
}

fn plan(action: PeopleAction, name: &str, member: Option<(u32, &str, u32)>) -> PeoplePlan {
    PeoplePlan {
        action,
        name: name.into(),
        uid: member.map(|(uid, ..)| uid),
        group: member.map(|(_, group, gid)| (group.into(), gid)),
    }
}

fn op(plan: &PeoplePlan) -> ShareOp {
    ShareOp::People(plan.clone())
}

#[tokio::test]
async fn each_change_runs_one_native_command() {
    use PeopleAction::*;
    let root = people();
    let family = |uid| Some((uid, "family", 1100));
    for (plan, args) in [
        (
            plan(CreateAccount, "eve", None),
            vec!["-M", "-s", "/usr/sbin/nologin", "-U", "eve"],
        ),
        (plan(CreateGroup, "team", None), vec!["team"]),
        (plan(Join, "ben", family(1001)), vec!["-a", "ben", "family"]),
        (
            plan(Leave, "anna", family(1000)),
            vec!["-d", "anna", "family"],
        ),
    ] {
        let answer = send(&root, &allowed(), false, op(&plan)).await;
        assert_eq!((answer.reason, answer.payload), (None, Payload::None));
        assert_eq!(root.commands().last().unwrap(), &args);
        // The same again is another state than the reviewed one.
        let again = send(&root, &allowed(), false, op(&plan)).await;
        assert!(matches!(again.reason, Some(Reason::Stale | Reason::Exists)));
    }
    assert_eq!(root.commands().len(), 4);
}

#[tokio::test]
async fn whether_people_may_change_is_told_apart_from_shares() {
    for (grants, read_only, reason) in [
        (allowed(), false, None),
        (allowed(), true, Some(Reason::ReadOnly)),
        (
            grants().with_smb_users(true),
            false,
            Some(Reason::PeopleNotGranted),
        ),
        (Grants::default(), false, Some(Reason::PeopleNotGranted)),
    ] {
        let answer = send(&people(), &grants, read_only, ShareOp::MayChangePeople).await;
        assert_eq!((answer.reason, answer.payload), (reason, Payload::None));
    }
}

#[tokio::test]
async fn a_request_past_serve_gets_no_way_to_root() {
    use PeopleAction::*;
    let join = |name, uid, group, gid| plan(Join, name, Some((uid, group, gid)));
    let good = join("ben", 1001, "family", 1100);
    for (plan, grants, read_only, reason) in [
        (good.clone(), grants(), false, Reason::PeopleNotGranted),
        (good.clone(), allowed(), true, Reason::ReadOnly),
        (
            join("anna", 1000, "sudo", 27),
            allowed(),
            false,
            Reason::SystemGroup,
        ),
        (
            join("anna", 1000, "sudo", 1100),
            allowed(),
            false,
            Reason::SystemGroup,
        ),
        (
            join("anna", 1000, "docker", 1200),
            allowed(),
            false,
            Reason::SystemGroup,
        ),
        (
            plan(CreateGroup, "admin", None),
            allowed(),
            false,
            Reason::SystemGroup,
        ),
        (
            plan(CreateAccount, "admin", None),
            allowed(),
            false,
            Reason::SystemGroup,
        ),
        (
            join("root", 0, "family", 1100),
            allowed(),
            false,
            Reason::NoPerson,
        ),
        (
            join("mail", 8, "family", 1100),
            allowed(),
            false,
            Reason::NoPerson,
        ),
        (
            plan(CreateAccount, "-o", None),
            allowed(),
            false,
            Reason::BadRequest,
        ),
        (
            plan(CreateGroup, "mail", None),
            allowed(),
            false,
            Reason::Exists,
        ),
        // Another account or group has the number by now.
        (
            join("ben", 1002, "family", 1100),
            allowed(),
            false,
            Reason::Stale,
        ),
        (
            join("ben", 1001, "family", 1101),
            allowed(),
            false,
            Reason::Stale,
        ),
        (
            join("anna", 1000, "family", 1100),
            allowed(),
            false,
            Reason::Stale,
        ),
    ] {
        let root = people();
        let answer = send(&root, &grants, read_only, op(&plan)).await;
        assert_eq!(answer.reason, Some(reason), "{plan:?}");
        assert!(root.commands().is_empty(), "{plan:?}");
    }
    let root = people().failing();
    let answer = send(&root, &allowed(), false, op(&good)).await;
    assert_eq!(answer.reason, Some(Reason::CommandFailed));

    // The command says that it worked, but nothing changed.
    let root = people();
    root.after(Query::Groups, common::ok(GROUPS.as_bytes()));
    let answer = send(&root, &allowed(), false, op(&good)).await;
    assert_eq!(answer.reason, Some(Reason::Unverified));
}

#[tokio::test]
async fn the_history_names_an_account_only_after_the_change() {
    let root = people();
    let scratch = Scratch::new();
    let listen = Listen {
        grants: allowed(),
        ..scratch.listen(own_uid())
    };
    let create = plan(PeopleAction::CreateAccount, "eve", None);
    for (result, objects) in [
        ("done", &["eve"][..]),
        // It exists by now. A name that is refused may be a password in the wrong field.
        ("exists", &[]),
    ] {
        let (mut ours, theirs) = tokio::net::UnixStream::pair().unwrap();
        let mut request = zino_helper::ShareRequest::new(op(&create));
        request.person = Some("ada".into());
        let mut body = serde_json::to_vec(&request).unwrap();
        body.push(b'\n');
        tokio::io::AsyncWriteExt::write_all(&mut ours, &body)
            .await
            .unwrap();
        let entry = helper::answer(&root, &listen, theirs).await.unwrap();
        let change = entry.change.unwrap();
        assert_eq!(change.op, "share.people");
        assert_eq!(change.person.as_deref(), Some("ada"));
        assert_eq!(
            (change.result.as_str(), change.objects),
            (result, objects.iter().map(|s| (*s).to_owned()).collect())
        );
    }
}
