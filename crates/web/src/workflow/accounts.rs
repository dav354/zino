//! People and groups of the host, and who can sign in over SMB (ADR 0047).

use std::collections::BTreeMap;
use std::path::Path;

use super::shares::{Pending, ask};
use super::{Access, PassphraseProblem, Problem};
use crate::messages::{self, Kind};
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::accounts::{self, Names, PeopleAction, PeoplePlan, PeopleRefused};
use zino_core::acl::{Acl, ENTER, Permissions, READ, WRITE, bits};
use zino_core::change::Passphrase;
use zino_core::query::{Query, Runner};
use zino_core::reason::Reason;
use zino_core::share::{
    self, AccountAction, AccountPlan, AccountRefused, SmbAccounts, SmbShare, password_fits,
};
use zino_helper::{Payload, ShareOp};

/// The names behind the numbers of a review.
#[derive(Default)]
pub(crate) struct Accounts {
    pub(crate) users: Names,
    pub(crate) groups: Names,
}

impl Accounts {
    /// Without `getent` there are only numbers.
    pub(crate) async fn read(runner: &impl Runner) -> Self {
        let (users, groups) =
            futures_util::future::join(runner.run(Query::Users), runner.run(Query::Groups)).await;
        Self {
            users: Names::parse(users.capture()).unwrap_or_default(),
            groups: Names::parse(groups.capture()).unwrap_or_default(),
        }
    }

    /// Those of `share` whom the permissions of its directory give less than the share does.
    pub(crate) fn hindered<'a>(
        &self,
        share: &'a SmbShare,
        directory: &Permissions,
    ) -> Vec<&'a share::Access> {
        let hindered = |access: &&share::Access| {
            let allowed = accounts::allowed(&self.users, &self.groups, directory, &access.who);
            allowed.is_some_and(|(read, write)| !read || access.write && !write)
        };
        share.accounts.iter().filter(hindered).collect()
    }

    /// The permissions `now`, and what `share` promises to people whom they keep out. Nobody
    /// loses anything. `None` if there is nothing to add, or if new files get other access than
    /// the directory itself, which Zino would overwrite.
    pub(crate) fn letting_in(&self, share: &SmbShare, now: &Permissions) -> Option<Permissions> {
        let plain = Acl {
            group: bits(now.owner.mode, 3),
            ..Acl::default()
        };
        let acl = now.acl.as_ref().unwrap_or(&plain);
        let passed = now.inherited.as_ref();
        if passed.is_some_and(|(_, passed)| now.acl.as_ref() != Some(passed)) {
            return None;
        }
        // A wider mask must not give the others more than they have.
        let kept = |entries: &BTreeMap<u32, u8>| -> BTreeMap<u32, u8> {
            let kept = entries.iter().map(|(id, bits)| (*id, acl.effective(*bits)));
            kept.collect()
        };
        let (mut users, mut groups) = (kept(&acl.users), kept(&acl.groups));
        let mut owner = now.owner;
        let group = acl.effective(acl.group);
        owner.mode = owner.mode & !0o070 | u32::from(group) << 3;
        for access in self.hindered(share, now) {
            let wanted = if access.write {
                READ | WRITE | ENTER
            } else {
                READ | ENTER
            };
            // Accounts and groups of the system get nothing here; the warning about them stays.
            let (entries, id) = match access.who.strip_prefix('@') {
                Some(name) => (&mut groups, self.groups.person(name)),
                None => (&mut users, self.users.person(&access.who)),
            };
            match id {
                None => {}
                Some(id) if id == owner.uid && !access.who.starts_with('@') => {
                    owner.mode |= u32::from(wanted) << 6;
                }
                Some(id) => *entries.entry(id).or_default() |= wanted,
            }
        }
        let after = Permissions::granting(owner, users, groups);
        (after != *now).then_some(after)
    }

    /// Whether the account that Samba uses for guests may read and write there.
    pub(crate) fn guests(&self, directory: &Permissions) -> Option<(bool, bool)> {
        accounts::allowed(&self.users, &self.groups, directory, "nobody")
    }

    /// The accounts for people, without root.
    pub(crate) fn people(&self) -> Vec<&str> {
        let ids = self.users.people().into_iter();
        let names = ids.filter_map(|id| self.users.name(id));
        names
            .filter(|name| self.users.person(name).is_some())
            .collect()
    }

    /// The groups for people, without those that only hold the account of the same name.
    pub(crate) fn shared_groups(&self) -> Vec<&str> {
        let ids = self.groups.people().into_iter();
        let names = ids.filter_map(|id| self.groups.name(id));
        names.filter(|name| self.shared_group(name)).collect()
    }

    pub(crate) fn shared_group(&self, name: &str) -> bool {
        self.groups.person(name).is_some() && self.users.person(name).is_none()
    }

    pub(crate) fn describe(&self, found: &Permissions) -> String {
        let owner = found.owner;
        let mut text = format!(
            "owner {}, group {}, mode {:04o}",
            self.users.label(owner.uid),
            self.groups.label(owner.gid),
            owner.mode
        );
        let mode = owner.mode & 0o777;
        let inherited = found.acl.clone().map(|acl| (mode, acl));
        let end = match found.inherited == inherited {
            true => "",
            false => "; new files get other access",
        };
        let Some(acl) = &found.acl else {
            return text + end;
        };
        let mut add = |who: String, bits| {
            text += &format!(", {who}: {}", access_name(acl.effective(bits)));
        };
        add("the group".into(), acl.group);
        for (id, bits) in &acl.users {
            add(self.users.label(*id), *bits);
        }
        for (id, bits) in &acl.groups {
            add(format!("group {}", self.groups.label(*id)), *bits);
        }
        text + end
    }
}

/// What someone may do in a directory.
pub(crate) fn access_name(permissions: u8) -> String {
    let words = match permissions {
        1 => "enter only",
        2 => "write, not read or enter",
        3 => "write and enter, not read",
        4 => "read, not enter",
        5 => "read",
        6 => "read and write, not enter",
        7 => "read and write",
        _ => "no access",
    };
    words.into()
}

/// Which accounts can sign in over SMB, as only root can tell.
pub(crate) async fn accounts(socket: Option<&Path>) -> Result<SmbAccounts, Access> {
    match ask(socket, ShareOp::SmbUsers).await? {
        Payload::Accounts(accounts) => Ok(accounts),
        _ => Err(Access::NoScope),
    }
}

/// Whether the helper may change the accounts and groups of the host.
pub(crate) async fn may_change_people(socket: Option<&Path>) -> Result<(), Access> {
    ask(socket, ShareOp::MayChangePeople).await.map(|_| ())
}

async fn names(runner: &impl Runner) -> Result<(Names, Names), Problem> {
    let read = async |query| {
        let read = Names::parse(runner.run(query).await.capture());
        read.map_err(|e| Problem::Planning(read_failed("the accounts of this host", e)))
    };
    Ok((read(Query::Users).await?, read(Query::Groups).await?))
}

/// Plan one change to the accounts and groups of the host.
pub(crate) async fn people(
    runner: &impl Runner,
    socket: Option<&Path>,
    action: PeopleAction,
    name: &str,
    group: Option<&str>,
) -> Result<PeoplePlan, Problem> {
    may_change_people(socket).await.map_err(Problem::Access)?;
    let (users, groups) = names(runner).await?;
    PeoplePlan::inspect(&users, &groups, action, name, group).map_err(|refused| {
        let (kind, text) = match refused {
            PeopleRefused::Name => (
                Refused::Invalid,
                "A name has up to 32 lowercase letters, digits, - and _, and starts with a letter or _.",
            ),
            PeopleRefused::Taken => (Refused::Conflict, "This name is in use already."),
            PeopleRefused::NoPerson => (
                Refused::Invalid,
                "Only accounts of people can join or leave a group here.",
            ),
            PeopleRefused::SystemGroup => (
                Refused::Invalid,
                "Zino leaves groups of the system alone, and names that can stand for root.",
            ),
            PeopleRefused::Unchanged => (Refused::Conflict, "The group is already like this."),
        };
        Problem::Planning(refuse(kind, format!("{text} Nothing was planned.")))
    })
}

/// Whether Samba also sets Linux passwords, as far as `serve` can tell.
pub(crate) async fn password_sync(runner: &impl Runner) -> bool {
    let configuration = share::effective(runner.run(Query::Samba).await.capture());
    share::password_sync(configuration.as_deref().map_err(|error| *error))
}

/// Plan a change to who can sign in over SMB.
pub(crate) async fn account(
    runner: &impl Runner,
    socket: Option<&Path>,
    name: &str,
    action: AccountAction,
) -> Result<(AccountPlan, usize), Problem> {
    let known = accounts(socket).await.map_err(Problem::Access)?;
    if !known.changes {
        return Err(Problem::Access(Access::Refused(Reason::SmbUsersNotGranted)));
    }
    let (users, groups) = names(runner).await?;
    let synced = password_sync(runner).await;
    let plan = AccountPlan::inspect(&users, &groups, &known.entries, synced, name, action);
    let plan = plan.map_err(|refused| {
        Problem::Planning(match refused {
            AccountRefused::NoPerson => refuse(
                Refused::Invalid,
                "Only accounts of people can sign in over SMB, not root or those of the system. Nothing was planned.".into(),
            ),
            AccountRefused::Unchanged => refuse(
                Refused::Conflict,
                format!("The SMB account of {name} is already like this. Nothing was planned."),
            ),
            AccountRefused::PasswordSync => {
                let reason = Reason::PasswordSync;
                let text = messages::reason(reason, Kind::Accounts);
                Refusal {
                    reason: Some(reason),
                    ..refuse(
                        Refused::Conflict,
                        text.replace("Nothing ran.", "Nothing was planned."),
                    )
                }
            }
        })
    })?;
    Ok((plan, known.minimum.max(Passphrase::MIN_BYTES)))
}

/// The password an account plan takes from the Apply form, checked before anything runs.
pub(crate) fn password(
    pending: &Pending,
    password: Option<Passphrase>,
    repeated: Option<Passphrase>,
) -> Result<Option<Passphrase>, PassphraseProblem> {
    let minimum = match pending {
        Pending::Account(plan, minimum) if plan.needs_password() => *minimum,
        _ if password.is_some() || repeated.is_some() => return Err(PassphraseProblem::Unexpected),
        _ => return Ok(None),
    };
    if password != repeated {
        return Err(PassphraseProblem::Mismatch);
    }
    let fits = |password: &Passphrase| password.valid() && password_fits(password, minimum);
    let password = password.filter(fits).ok_or(PassphraseProblem::Invalid)?;
    Ok(Some(password))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zino_core::change::Owner;
    use zino_core::zpool::Capture;

    #[test]
    fn guests_have_the_rights_of_nobody() {
        let names = |text: &str| {
            let stdout = text.as_bytes();
            Names::parse(Capture::Success {
                stdout,
                stderr: b"",
            })
            .unwrap()
        };
        let accounts = Accounts {
            users: names("nobody:x:65534:65534::/:/bin/false\n"),
            groups: names("nogroup:x:65534:\n"),
        };
        let guests = |mode| {
            let (uid, gid) = (0, 0);
            accounts.guests(&Permissions::plain(Owner { uid, gid, mode }))
        };
        assert_eq!(guests(0o770), Some((false, false)));
        assert_eq!(guests(0o775), Some((true, false)));
        assert_eq!(guests(0o777), Some((true, true)));
    }
}
