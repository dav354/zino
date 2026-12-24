//! Shares through one draft for the host, reviewed plans and the helper (ADR 0033).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;

use super::{Access, Change, PassphraseProblem, Problem};
use crate::locked;
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::accounts::{self, Names, PeopleAction, PeoplePlan, PeopleRefused};
use zino_core::acl::{Permissions, letters};
use zino_core::change::{Directory, Passphrase, Target};
use zino_core::dataset::{self, Dataset, DatasetKind, Sharing};
use zino_core::query::{Query, Runner};
use zino_core::reason::Reason;
use zino_core::share::{
    self, AccountAction, AccountPlan, AccountRefused, Changes, Connection, Export, ExportPlan,
    Files, OWN_EXPORTS, OWN_SHARES, Protocol, Reading, SAMBA, SmbAccounts, SmbChanges, SmbPlan,
    SmbShare, key, own_exports, password_fits,
};
use zino_core::zpool::ReadError;
use zino_helper::{
    self as helper, Grant, Payload, ShareOp, ShareRequest, Unreachable, WithPassphrase,
};

/// Wanted shares of both servers.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) samba: SmbChanges,
    pub(crate) exports: Changes,
}

impl Wanted {
    pub(crate) fn len(&self) -> usize {
        self.samba.len() + self.exports.len()
    }
}

/// Wanted changes that nobody applied yet. They end with `serve`.
#[derive(Default)]
pub(crate) struct Draft(Mutex<Wanted>);

impl Draft {
    pub(crate) fn len(&self) -> usize {
        locked(&self.0).len()
    }

    pub(crate) fn wanted(&self) -> Wanted {
        locked(&self.0).clone()
    }

    pub(crate) fn clear(&self) {
        *locked(&self.0) = Wanted::default();
    }

    /// Forget what was applied, but not what someone changed again meanwhile.
    fn applied(&self, done: &Wanted) {
        let mut draft = locked(&self.0);
        let same = |name: &String, wanted: &_| done.samba.get(name) == Some(wanted);
        draft.samba.retain(|name, wanted| !same(name, wanted));
        let same = |path: &String, wanted: &_| done.exports.get(path) == Some(wanted);
        draft.exports.retain(|path, wanted| !same(path, wanted));
    }
}

/// The helper's grants if it changes shares. `socket` is `None` when `serve` is read-only.
pub(crate) async fn access(socket: Option<&Path>) -> Result<Vec<Grant>, Access> {
    match ask(socket, ShareOp::Scope).await? {
        Payload::Scope(grants) => Ok(grants),
        _ => Err(Access::NoScope),
    }
}

/// Which accounts can sign in over SMB, as only root can tell.
pub(crate) async fn accounts(socket: Option<&Path>) -> Result<SmbAccounts, Access> {
    match ask(socket, ShareOp::Accounts).await? {
        Payload::Accounts(accounts) => Ok(accounts),
        _ => Err(Access::NoScope),
    }
}

/// Ask a helper that could change something.
async fn ask(socket: Option<&Path>, op: ShareOp) -> Result<Payload, Access> {
    let socket = socket.ok_or(Access::ServeReadOnly)?;
    let reply = helper::call(socket, &ShareRequest::new(op))
        .await
        .map_err(|unreachable| match unreachable {
            Unreachable::NotRunning => Access::NotRunning,
            Unreachable::NoAnswer => Access::NoAnswer,
        })?;
    if reply.result == Err(Reason::UnsupportedVersion) {
        return Err(Access::Outdated);
    }
    if reply.read_only {
        return Err(Access::HelperReadOnly);
    }
    reply.result.map_err(Access::Refused)?;
    Ok(reply.evidence)
}

/// Everything that decides about a share, read once.
pub(crate) struct Host {
    pub(crate) files: Files,
    /// The configuration that Samba uses.
    samba: Result<String, ReadError>,
    pub(crate) datasets: BTreeMap<String, Dataset>,
    native: BTreeMap<String, Sharing>,
}

impl Host {
    pub(crate) async fn read(runner: &impl Runner) -> Result<Self, Refusal> {
        let (files, samba, datasets, native) = futures_util::future::join4(
            runner.share_files(),
            async {
                match runner.servers().smb {
                    true => share::effective(runner.run(Query::Samba).await.capture()),
                    false => Err(ReadError::Unavailable),
                }
            },
            runner.run(Query::DatasetList),
            runner.run(Query::Sharing),
        )
        .await;
        Ok(Self {
            files,
            samba,
            datasets: dataset::list(datasets.capture()).map_err(|e| read_failed("datasets", e))?,
            native: dataset::sharing(native.capture())
                .map_err(|e| read_failed("the OpenZFS sharing properties", e))?,
        })
    }

    fn reading(&self) -> Reading<'_> {
        Reading {
            files: &self.files,
            datasets: &self.datasets,
            native: &self.native,
        }
    }

    fn exports(&self, changes: &Changes) -> Result<Option<ExportPlan>, Refusal> {
        planned(ExportPlan::inspect(&self.reading(), changes), Protocol::Nfs)
    }

    fn samba(&self, changes: &SmbChanges) -> Result<Option<SmbPlan>, Refusal> {
        let samba = self.samba.as_deref().map_err(|error| *error);
        planned(
            SmbPlan::inspect(&self.reading(), samba, changes),
            Protocol::Smb,
        )
    }

    /// Where `dataset` is mounted and which GUID it has.
    pub(crate) fn mounted(&self, dataset: &str) -> Result<(String, u64), Refusal> {
        let found = self.datasets.get(dataset).ok_or_else(|| {
            refuse(
                Refused::NotFound,
                format!("Dataset {dataset} is not in the current reading. Nothing was planned."),
            )
        })?;
        match &found.kind {
            DatasetKind::Filesystem {
                mounted: true,
                mountpoint,
            } if mountpoint.value.starts_with('/') => Ok((mountpoint.value.clone(), found.guid)),
            _ => Err(refuse(
                Refused::Conflict,
                format!(
                    "{dataset} is not mounted by OpenZFS. Mount it first. Nothing was planned."
                ),
            )),
        }
    }

    /// Zino's export of `path`, if it has one.
    pub(crate) fn saved(&self, path: &str) -> Option<Export> {
        let files = self.files.exports.as_ref().ok()?;
        own_exports(files)?.into_iter().find(|e| e.path == path)
    }

    /// Every Samba share of Zino, or none while its file cannot be used.
    pub(crate) fn saved_smb(&self) -> Vec<SmbShare> {
        let own = self.files.own_shares.as_deref().ok();
        own.and_then(share::own_shares).unwrap_or_default()
    }

    /// Refuse a form that nothing could come of.
    pub(crate) fn smb_ready(&self) -> Result<(), Refusal> {
        // No change at all is refused for the same reasons as any other.
        self.samba(&SmbChanges::new()).map(|_| ())
    }

    /// The mounted filesystems below `path`, which clients see as empty directories.
    pub(crate) fn below(&self, path: &str) -> Vec<&str> {
        dataset::mounted_below(&self.datasets, path)
    }
}

/// `None` if everything is as wanted already.
fn planned<T>(plan: Result<T, share::Refused>, protocol: Protocol) -> Result<Option<T>, Refusal> {
    let (what, own, other) = match protocol {
        Protocol::Nfs => (
            "the NFS exports",
            OWN_EXPORTS,
            "another file in /etc/exports.d",
        ),
        Protocol::Smb => ("the Samba configuration", OWN_SHARES, SAMBA),
    };
    let (kind, text) = match plan {
        Ok(plan) => return Ok(Some(plan)),
        Err(share::Refused::Unchanged) => return Ok(None),
        Err(share::Refused::Read(error)) => return Err(read_failed(what, error)),
        Err(share::Refused::Foreign) => (
            Refused::Conflict,
            format!(
                "{own} was changed by hand, so Zino leaves it alone. Move its lines to {other} first."
            ),
        ),
        // At the end of the file it changes the meaning of no other line.
        Err(share::Refused::NotIncluded) => (
            Refused::Conflict,
            format!(
                "Samba does not read Zino's shares yet. Run this once: echo 'include = {OWN_SHARES}' | sudo tee -a {SAMBA}"
            ),
        ),
        Err(share::Refused::Wanted(why)) => (Refused::Invalid, why),
    };
    let end = if text.ends_with('.') { "" } else { "." };
    Err(refuse(kind, format!("{text}{end} Nothing was planned.")))
}

/// Put one wanted export into the draft, or its end. One that changes nothing leaves the draft.
pub(crate) fn save(
    draft: &Draft,
    host: &Host,
    path: &str,
    wanted: Option<Export>,
) -> Result<(), Refusal> {
    let plan = host.exports(&Changes::from([(path.to_owned(), wanted.clone())]))?;
    let mut draft = locked(&draft.0);
    match plan {
        Some(_) => draft.exports.insert(path.into(), wanted),
        None => draft.exports.remove(path),
    };
    Ok(())
}

/// Refuse a new name that another share of Zino has, because it would take its place.
pub(crate) fn free_name(
    draft: &Draft,
    host: &Host,
    former: &str,
    name: &str,
) -> Result<(), Refusal> {
    let wanted = key(name);
    let taken = match locked(&draft.0).samba.get(&wanted) {
        Some(waiting) => waiting.is_some(),
        None => host.saved_smb().iter().any(|s| key(&s.name) == wanted),
    };
    if taken && wanted != key(former) {
        let text = format!("Another share already has the name {name}. Nothing was planned.");
        return Err(refuse(Refused::Conflict, text));
    }
    Ok(())
}

/// The same for Samba shares. A new name is the end of the old share and a new one.
pub(crate) fn save_smb(draft: &Draft, host: &Host, changes: SmbChanges) -> Result<(), Refusal> {
    host.samba(&changes)?;
    let saved = host.saved_smb();
    let mut draft = locked(&draft.0);
    for (name, wanted) in changes {
        if saved.iter().find(|share| key(&share.name) == name) == wanted.as_ref() {
            draft.samba.remove(&name);
        } else {
            draft.samba.insert(name, wanted);
        }
    }
    Ok(())
}

/// A change waiting for Apply.
pub(crate) enum Pending {
    Shares(Reviewed),
    Directory(Directory, Accounts),
    /// With the shortest password that is acceptable.
    Account(AccountPlan, usize),
    People(PeoplePlan),
}

/// Whether the helper may change the accounts and groups of the host.
pub(crate) async fn may_change_people(socket: Option<&Path>) -> Result<(), Access> {
    ask(socket, ShareOp::MayChangePeople).await.map(|_| ())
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
    let read = async |query| {
        let read = Names::parse(runner.run(query).await.capture());
        read.map_err(|e| Problem::Planning(read_failed("the accounts of this host", e)))
    };
    let (users, groups) = (read(Query::Users).await?, read(Query::Groups).await?);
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

/// Plan a change to who can sign in over SMB.
pub(crate) async fn account(
    runner: &impl Runner,
    socket: Option<&Path>,
    name: &str,
    action: AccountAction,
) -> Result<(AccountPlan, usize), Problem> {
    let known = accounts(socket).await.map_err(Problem::Access)?;
    if !known.changes {
        return Err(Problem::Access(Access::Refused(Reason::AccountsNotGranted)));
    }
    let users = runner.run(Query::Users).await;
    let users = Names::parse(users.capture())
        .map_err(|e| Problem::Planning(read_failed("the accounts of this host", e)))?;
    let plan = AccountPlan::inspect(&users, &known.entries, name, action).map_err(|refused| {
        Problem::Planning(match refused {
            AccountRefused::NoPerson => refuse(
                Refused::Invalid,
                "Only accounts of people can sign in over SMB, not root or those of the system. Nothing was planned.".into(),
            ),
            AccountRefused::Unchanged => refuse(
                Refused::Conflict,
                format!("The SMB account of {name} is already like this. Nothing was planned."),
            ),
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

/// What the draft changes on each server.
pub(crate) struct Reviewed {
    pub(crate) samba: Option<SmbPlan>,
    pub(crate) exports: Option<ExportPlan>,
    /// The draft it was planned from.
    pub(crate) draft: Wanted,
}

impl Reviewed {
    /// What each request changes, in the order of the requests.
    pub(crate) fn parts(&self) -> Vec<&'static str> {
        let samba = self.samba.as_ref().map(|_| "SMB shares");
        samba
            .into_iter()
            .chain(self.exports.as_ref().map(|_| "NFS exports"))
            .collect()
    }

    /// Take the changes of the first `completed` requests out of the draft.
    pub(crate) fn applied(&self, draft: &Draft, completed: usize) {
        let done = |part| {
            self.parts()
                .iter()
                .take(completed)
                .any(|name| *name == part)
        };
        let mut applied = self.draft.clone();
        // What needed no request is as wanted already.
        if self.samba.is_some() && !done("SMB shares") {
            applied.samba.clear();
        }
        if self.exports.is_some() && !done("NFS exports") {
            applied.exports.clear();
        }
        draft.applied(&applied);
    }
}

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
        names
            .filter(|name| self.groups.person(name).is_some())
            .filter(|name| self.users.person(name).is_none())
            .collect()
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
    match permissions {
        0 => "no access".into(),
        5 => "read".into(),
        7 => "read and write".into(),
        // Without the right to enter, the others are worth little.
        other => letters(other),
    }
}

/// Plan the whole draft with the host it was read from.
pub(crate) async fn review(
    runner: &impl Runner,
    draft: Wanted,
) -> Result<(Reviewed, Host), Refusal> {
    let host = Host::read(runner).await?;
    let samba = match draft.samba.is_empty() {
        true => None,
        false => host.samba(&draft.samba)?,
    };
    let exports = match draft.exports.is_empty() {
        true => None,
        false => host.exports(&draft.exports)?,
    };
    if samba.is_none() && exports.is_none() {
        return Err(refuse(
            Refused::Conflict,
            "The shares are already like this. Nothing was planned.".into(),
        ));
    }
    let reviewed = Reviewed {
        samba,
        exports,
        draft,
    };
    Ok((reviewed, host))
}

/// Who uses Zino's Samba shares now, or `None` if nobody could tell.
pub(crate) async fn connections(socket: &Path) -> Option<BTreeSet<Connection>> {
    let request = ShareRequest::new(ShareOp::Connections);
    match helper::call(socket, &request).await.ok()?.evidence {
        Payload::Connections(used) => Some(used),
        _ => None,
    }
}

/// The top directory of `dataset` as it is now.
pub(crate) async fn top(
    runner: &impl Runner,
    dataset: &str,
) -> Result<(Target, String, Permissions), Refusal> {
    let host = Host::read(runner).await?;
    let (mountpoint, guid) = host.mounted(dataset)?;
    let found = runner.permissions(mountpoint.clone()).await;
    let found = found.map_err(|e| read_failed("the permissions of its top directory", e))?;
    let target = Target {
        name: dataset.into(),
        guid: guid.to_string(),
    };
    Ok((target, mountpoint, found))
}

pub(crate) async fn directory(
    runner: &impl Runner,
    dataset: &str,
    mut after: Permissions,
) -> Result<Directory, Refusal> {
    let (target, mountpoint, before) = top(runner, dataset).await?;
    // The form does not show the sticky bit, so it stays.
    after.owner.mode |= before.owner.mode & 0o1000;
    let enable = match after.acl {
        None => Vec::new(),
        Some(_) => {
            let types = runner.run(Query::AclTypes(dataset.into())).await;
            dataset::without_acls(types.capture(), dataset)
                .map_err(|e| read_failed("the property acltype", e))?
        }
    };
    let plan = Directory {
        dataset: target,
        mountpoint,
        before,
        after,
        enable,
    };
    if plan.supported() {
        Ok(plan)
    } else {
        Err(refuse(
            Refused::Invalid,
            "The permissions are already like this. Nothing was planned.".into(),
        ))
    }
}

impl Change for Pending {
    type Request = ShareRequest;

    async fn recheck(
        &self,
        runner: &impl Runner,
        socket: &Path,
    ) -> Result<(), (Problem, Option<Payload>)> {
        let same = match self {
            Self::Account(plan, _) => {
                return match account(runner, Some(socket), &plan.name, plan.action).await {
                    Ok((now, _)) if now == *plan => Ok(()),
                    Ok(_) => Err((Problem::Changed(None), None)),
                    Err(Problem::Planning(refusal)) => Err((Problem::Changed(Some(refusal)), None)),
                    Err(problem) => Err((problem, None)),
                };
            }
            Self::People(plan) => {
                let group = plan.group.as_ref().map(|(name, _)| name.as_str());
                let now = people(runner, Some(socket), plan.action, &plan.name, group).await;
                return match now {
                    Ok(now) if now == *plan => Ok(()),
                    Ok(_) => Err((Problem::Changed(None), None)),
                    Err(Problem::Planning(refusal)) => Err((Problem::Changed(Some(refusal)), None)),
                    Err(problem) => Err((problem, None)),
                };
            }
            Self::Shares(plan) => review(runner, plan.draft.clone())
                .await
                .map(|(now, _)| now.samba == plan.samba && now.exports == plan.exports),
            Self::Directory(plan, _) => directory(runner, &plan.dataset.name, plan.after.clone())
                .await
                .map(|now| now == *plan),
        };
        match same {
            Ok(true) => Ok(()),
            Ok(false) => Err((Problem::Changed(None), None)),
            Err(refusal) => Err((Problem::Changed(Some(refusal)), None)),
        }
    }

    fn requests(&self, passphrase: Option<Passphrase>) -> Vec<ShareRequest> {
        let ops = match self {
            Self::Shares(plan) => {
                let samba = plan.samba.clone().map(ShareOp::Samba);
                let exports = plan.exports.clone().map(ShareOp::Exports);
                samba.into_iter().chain(exports).collect()
            }
            Self::Directory(plan, _) => vec![ShareOp::Directory(Box::new(plan.clone()))],
            Self::Account(plan, _) => vec![ShareOp::Account(WithPassphrase {
                plan: plan.clone(),
                passphrase,
            })],
            Self::People(plan) => vec![ShareOp::People(plan.clone())],
        };
        ops.into_iter().map(ShareRequest::new).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zino_core::dataset::{Property, Source};

    #[test]
    fn a_change_made_during_apply_stays_in_the_draft() {
        let export = |write| Export {
            path: "/srv".into(),
            clients: vec![share::Access {
                who: "*".into(),
                write,
            }],
            asynchronous: false,
            trust_root: false,
            descendants: false,
        };
        let share = |write| SmbShare {
            name: "Media".into(),
            path: "/srv".into(),
            accounts: export(write).clients,
        };
        let draft = Draft::default();
        let reviewed = Wanted {
            samba: SmbChanges::from([("media".into(), Some(share(false))), ("old".into(), None)]),
            exports: Changes::from([("/srv".into(), Some(export(false))), ("/opt".into(), None)]),
        };
        let mut wanted = reviewed.clone();
        wanted.samba.insert("media".into(), Some(share(true)));
        wanted.exports.insert("/srv".into(), Some(export(true)));
        *locked(&draft.0) = wanted.clone();
        draft.applied(&reviewed);
        wanted.samba.remove("old");
        wanted.exports.remove("/opt");
        assert_eq!((draft.len(), draft.wanted()), (2, wanted));
        draft.clear();
        assert_eq!(draft.len(), 0);
    }

    #[test]
    fn a_host_tells_what_is_mounted_and_saved() {
        let filesystem = |at: &str, mounted| Dataset {
            guid: 7,
            used_bytes: 0,
            available_bytes: 0,
            referenced_bytes: 0,
            kind: DatasetKind::Filesystem {
                mounted,
                mountpoint: Property {
                    value: at.into(),
                    source: Source::Default,
                },
            },
        };
        let export = |path: &str| Export {
            path: path.into(),
            clients: vec![share::Access {
                who: "*".into(),
                write: false,
            }],
            asynchronous: false,
            trust_root: false,
            descendants: false,
        };
        let own = share::write_exports(&[export("/srv"), export("/srv-old")]);
        let host = Host {
            samba: Ok(String::new()),
            files: Files {
                exports: Ok(vec![(OWN_EXPORTS.into(), own)]),
                ..Files::default()
            },
            datasets: BTreeMap::from([
                ("a".into(), filesystem("/", true)),
                ("b".into(), filesystem("/srv", true)),
                ("b/in".into(), filesystem("/srv/in", true)),
                ("b/off".into(), filesystem("/srv/off", false)),
                ("c".into(), filesystem("/srv-old", true)),
                ("d".into(), filesystem("legacy", true)),
            ]),
            native: BTreeMap::new(),
        };
        assert_eq!(host.mounted("b").ok(), Some(("/srv".into(), 7)));
        for name in ["b/off", "d", "none"] {
            assert!(host.mounted(name).is_err(), "{name}");
        }
        assert_eq!(host.saved("/srv-old"), Some(export("/srv-old")));
        assert_eq!(host.saved("/srv/in"), None);
        assert_eq!(host.below("/srv"), ["b/in"]);
        assert_eq!(host.below("/"), ["b", "b/in", "c"]);
    }
}
