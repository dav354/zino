//! Shares through one draft for the host, reviewed plans and the helper (ADR 0033).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;

use super::accounts::{Accounts, account, people};
use super::{Access, Change, Problem};
use crate::locked;
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::accounts::PeoplePlan;
use zino_core::acl::Permissions;
use zino_core::change::{Create, Directory, Passphrase, Target};
use zino_core::dataset::{self, Dataset, DatasetKind, Property, Sharing, Source};
use zino_core::format::quote;
use zino_core::query::{Query, Runner};
use zino_core::share::{
    self, AccountPlan, Changes, Connection, Export, ExportPlan, Files, NFS_CONF_DIR, NfsRestart,
    NfsServer, NfsSettings, NfsSettingsPlan, OWN_EXPORTS, OWN_NFS_CONF, OWN_SHARES, Offer,
    Protocol, Reading, SAMBA, SmbChanges, SmbPlan, SmbShare, Takeover, key, own_exports,
};
use zino_core::zpool::ReadError;
use zino_helper::{self as helper, Payload, Scope, ShareOp, ShareRequest, WithPassphrase};

/// Wanted shares of both servers.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) samba: SmbChanges,
    pub(crate) exports: Changes,
    /// Shared directories that let in whom their Samba shares name.
    pub(crate) directories: BTreeSet<String>,
}

impl Wanted {
    /// The permissions belong to their share, if that changes too.
    pub(crate) fn len(&self) -> usize {
        self.samba.len() + self.exports.len() + self.alone().count()
    }

    fn alone(&self) -> impl Iterator<Item = &String> {
        let shared = |path: &&String| self.samba.values().flatten().any(|s| s.path == **path);
        self.directories.iter().filter(move |path| !shared(path))
    }

    /// Each change in words, with the name that takes it out of the draft.
    pub(crate) fn entries(&self, host: Option<&Host>) -> Vec<Entry> {
        let saved = host.map(Host::saved_smb).unwrap_or_default();
        let smb = self.samba.iter().map(|(name, wanted)| {
            let before = saved.iter().find(|share| key(&share.name) == *name);
            let shown = wanted.as_ref().or(before).map_or(name, |share| &share.name);
            Entry {
                what: verb(before.is_some(), wanted.is_some()),
                title: format!("SMB share {shown}"),
                kind: EntryKind::Smb,
                name: name.clone(),
            }
        });
        let nfs = self.exports.iter().map(|(path, wanted)| {
            let before = host.is_some_and(|host| host.saved(path).is_some());
            Entry {
                what: verb(before, wanted.is_some()),
                title: format!("NFS export {path}"),
                kind: EntryKind::Nfs,
                name: path.clone(),
            }
        });
        let directories = self.alone().map(|path| Entry {
            what: "Change",
            title: format!("permissions of {path}"),
            kind: EntryKind::Directory,
            name: path.clone(),
        });
        smb.chain(nfs).chain(directories).collect()
    }
}

fn verb(before: bool, after: bool) -> &'static str {
    match (before, after) {
        (_, false) => "Remove",
        (true, true) => "Change",
        (false, true) => "Add",
    }
}

fn past(before: bool, after: bool) -> &'static str {
    match (before, after) {
        (_, false) => "removed",
        (true, true) => "changed",
        (false, true) => "added",
    }
}

/// One change of a draft.
pub(crate) struct Entry {
    pub(crate) what: &'static str,
    pub(crate) title: String,
    pub(crate) kind: EntryKind,
    /// How the draft finds it.
    pub(crate) name: String,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EntryKind {
    Smb,
    Nfs,
    /// The permissions of a directory whose share does not change.
    Directory,
}

impl EntryKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Smb => "smb",
            Self::Nfs => "nfs",
            Self::Directory => "directory",
        }
    }
}

/// Wanted changes that nobody applied yet, and who made them. They end with `serve`.
#[derive(Default)]
pub(crate) struct Draft(Mutex<Wanted>, Mutex<BTreeSet<String>>);

impl Draft {
    pub(crate) fn len(&self) -> usize {
        locked(&self.0).len()
    }

    pub(crate) fn wanted(&self) -> Wanted {
        locked(&self.0).clone()
    }

    pub(crate) fn clear(&self) {
        *locked(&self.0) = Wanted::default();
        locked(&self.1).clear();
    }

    /// Everyone who changed it. It belongs to the host, not to a session.
    pub(crate) fn people(&self) -> Vec<String> {
        locked(&self.1).iter().cloned().collect()
    }

    pub(crate) fn touched(&self, person: &str) {
        let empty = self.len() == 0;
        let mut people = locked(&self.1);
        if empty {
            people.clear();
        } else {
            people.insert(person.into());
        }
    }

    /// Take one change out again, with the permissions that belong to it.
    pub(crate) fn forget(&self, kind: EntryKind, name: &str) {
        let mut draft = locked(&self.0);
        match kind {
            EntryKind::Smb => {
                if let Some(Some(share)) = draft.samba.remove(name) {
                    draft.directories.remove(&share.path);
                }
            }
            EntryKind::Nfs => drop(draft.exports.remove(name)),
            EntryKind::Directory => drop(draft.directories.remove(name)),
        }
    }

    /// Whether the directory at `path` lets in whom its shares name.
    pub(crate) fn let_in(&self, path: &str, wanted: bool) {
        let mut draft = locked(&self.0);
        match wanted {
            true => drop(draft.directories.insert(path.into())),
            false => drop(draft.directories.remove(path)),
        }
    }

    /// Take out the shares whose dataset is gone, because nobody could ever apply them, and
    /// name them. One that is only not mounted stays.
    pub(crate) fn without_gone(&self, host: &Host) -> Vec<String> {
        let gone = |path: &str| host.dataset_at(path).is_none();
        let mut lost = Vec::new();
        let mut draft = locked(&self.0);
        draft.samba.retain(|_, wanted| {
            let share = wanted.as_ref().filter(|share| gone(&share.path));
            lost.extend(share.map(|share| format!("SMB share {}", share.name)));
            share.is_none()
        });
        draft.exports.retain(|path, wanted| {
            let lose = wanted.is_some() && gone(path);
            lost.extend(lose.then(|| format!("NFS export {path}")));
            !lose
        });
        draft.directories.retain(|path| !gone(path));
        lost
    }

    /// Forget what was applied, but not what someone changed again meanwhile.
    fn applied(&self, done: &Wanted) {
        let mut draft = locked(&self.0);
        let same = |name: &String, wanted: &_| done.samba.get(name) == Some(wanted);
        draft.samba.retain(|name, wanted| !same(name, wanted));
        let same = |path: &String, wanted: &_| done.exports.get(path) == Some(wanted);
        draft.exports.retain(|path, wanted| !same(path, wanted));
        draft
            .directories
            .retain(|path| !done.directories.contains(path));
    }
}

/// The helper's grants if it changes shares. `socket` is `None` when `serve` is read-only.
pub(crate) async fn access(socket: Option<&Path>) -> Result<Scope, Access> {
    match ask(socket, ShareOp::Scope).await? {
        Payload::Scope(scope) => Ok(scope),
        _ => Err(Access::NoScope),
    }
}

pub(super) async fn ask(socket: Option<&Path>, op: ShareOp) -> Result<Payload, Access> {
    super::ask(socket, &ShareRequest::new(op)).await
}

/// Stands for the GUID that OpenZFS has not chosen yet, with as many digits as one can have.
pub(crate) const NEW: u64 = u64::MAX;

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

    /// The host as it will be once the filesystem of `plan` exists and is mounted at `path`.
    pub(crate) fn with(mut self, plan: &Create, path: &str) -> Self {
        let filesystem = Dataset {
            guid: NEW,
            used_bytes: 0,
            available_bytes: 0,
            referenced_bytes: 0,
            kind: DatasetKind::Filesystem {
                mounted: true,
                mountpoint: Property {
                    value: path.into(),
                    source: Source::Local,
                },
            },
        };
        self.datasets.insert(plan.name.clone(), filesystem);
        if let Some(parent) = self.native.get(&plan.parent.name) {
            let sharing = Sharing {
                mountable: true,
                protected: false,
                ..parent.clone()
            };
            self.native.insert(plan.name.clone(), sharing);
        }
        self
    }

    /// The filesystem that belongs at `path`, mounted or not, with its GUID.
    pub(crate) fn dataset_at(&self, path: &str) -> Option<(&str, u64)> {
        let at = |dataset: &Dataset| match &dataset.kind {
            DatasetKind::Filesystem { mountpoint, .. } => mountpoint.value == path,
            _ => false,
        };
        let mut found = self.datasets.iter().filter(|(_, dataset)| at(dataset));
        found
            .next()
            .map(|(name, dataset)| (name.as_str(), dataset.guid))
    }

    /// Where `dataset` is mounted and which GUID it has.
    pub(crate) fn mounted(&self, dataset: &str) -> Result<(String, u64), Refusal> {
        let found = self.datasets.get(dataset).ok_or_else(|| {
            refuse(
                Refused::NotFound,
                format!("Dataset {dataset} is not in the current reading. Nothing was planned."),
            )
        })?;
        let path = found.mounted_at().ok_or_else(|| {
            refuse(
                Refused::Conflict,
                format!(
                    "{dataset} is not mounted by OpenZFS. Mount it first with `zfs mount {}` as root. Nothing was planned.",
                    quote(dataset)
                ),
            )
        })?;
        Ok((path.to_owned(), found.guid))
    }

    /// Zino's export of `path`, if it has one.
    pub(crate) fn saved(&self, path: &str) -> Option<Export> {
        let files = self.files.exports.as_ref().ok()?;
        own_exports(files)?.into_iter().find(|e| e.path == path)
    }

    /// Whether `setuid` programs and device files work in `dataset` now.
    pub(crate) fn programs(&self, dataset: &str) -> bool {
        self.native.get(dataset).is_some_and(|now| now.programs)
    }

    /// Every Samba share of Zino, or none while its file cannot be used.
    pub(crate) fn saved_smb(&self) -> Vec<SmbShare> {
        let own = self.files.own_shares.as_deref().ok();
        own.and_then(share::own_shares).unwrap_or_default()
    }

    /// The export of `path` in other files or by OpenZFS.
    pub(crate) fn foreign_export(&self, path: &str) -> Option<Takeover<Export>> {
        share::foreign_export(&self.reading(), path)
    }

    /// The Samba share `name` of `path` in other files or by OpenZFS.
    pub(crate) fn foreign_smb(&self, name: &str, path: &str) -> Option<Takeover<SmbShare>> {
        share::foreign_smb(&self.reading(), self.samba.as_deref().ok()?, name, path)
    }

    /// Refuse a form that nothing could come of.
    pub(crate) fn smb_ready(&self) -> Result<(), Refusal> {
        // No change at all is refused for the same reasons as any other.
        self.samba(&SmbChanges::new()).map(|_| ())
    }

    /// Samba's configuration, which a planned share has read already.
    pub(crate) fn configuration(&self) -> &str {
        self.samba.as_deref().unwrap_or_default()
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
                "Samba does not read Zino's shares yet. Run this once as root: echo 'include = {OWN_SHARES}' >> {SAMBA}"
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
    wanted: Option<Offer>,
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

/// Every Samba share of Zino as it would be with the draft.
pub(crate) fn drafted_smb(draft: &Wanted, host: &Host) -> BTreeMap<String, SmbShare> {
    let saved = host.saved_smb().into_iter();
    let mut shares: BTreeMap<_, _> = saved.map(|s| (key(&s.name), s)).collect();
    for (name, wanted) in &draft.samba {
        match wanted {
            Some(share) => shares.insert(name.clone(), share.clone()),
            None => shares.remove(name),
        };
    }
    shares
}

/// Give all shares of Zino the options for Mac clients of the one in `changes`.
fn same_for_mac(draft: &Wanted, host: &Host, changes: &mut SmbChanges) {
    let Some(mac) = changes.values().flatten().map(|share| share.mac).next() else {
        return;
    };
    // The plan starts from the saved shares, so it also needs what the draft does to them.
    let saved = host.saved_smb().into_iter();
    let mut unlike: BTreeMap<_, _> = saved.map(|s| (key(&s.name), s)).collect();
    unlike.retain(|_, share| share.mac != mac);
    let others = drafted_smb(draft, host).into_iter();
    let others = others.filter(|(name, share)| share.mac != mac || unlike.contains_key(name));
    let mut wanted: SmbChanges = unlike.keys().map(|name| (name.clone(), None)).collect();
    wanted.extend(others.map(|(name, share)| (name, Some(SmbShare { mac, ..share }))));
    for (name, share) in wanted {
        changes.entry(name).or_insert(share);
    }
}

/// Refuse to take over a share that still exists elsewhere, also under a new name.
pub(crate) fn gone(host: &Host, former: &str, path: &str) -> Result<(), Refusal> {
    match host.foreign_smb(former, path) {
        None => Ok(()),
        Some(_) => Err(refuse(
            Refused::Conflict,
            format!(
                "Zino does not define the share {former}. Remove it there first. Nothing was planned."
            ),
        )),
    }
}

/// The same for Samba shares. A new name is the end of the old share and a new one.
pub(crate) fn save_smb(draft: &Draft, host: &Host, mut changes: SmbChanges) -> Result<(), Refusal> {
    same_for_mac(&draft.wanted(), host, &mut changes);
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
    RestartNfs(NfsRestart),
    NfsSettings(NfsSettingsPlan),
}

/// What the draft changes on each server.
#[derive(Clone, PartialEq)]
pub(crate) struct Reviewed {
    pub(crate) samba: Option<SmbPlan>,
    pub(crate) exports: Option<ExportPlan>,
    /// The permissions of shared directories. They follow the shares, which work without them.
    pub(crate) directories: Vec<Directory>,
    /// The draft it was planned from.
    pub(crate) draft: Wanted,
}

impl Reviewed {
    /// What each request changes, in the order of the requests.
    pub(crate) fn parts(&self) -> Vec<&'static str> {
        let samba = self.samba.as_ref().map(|_| "SMB shares");
        let directories = self.directories.iter().map(|_| "directory permissions");
        samba
            .into_iter()
            .chain(self.exports.as_ref().map(|_| "NFS exports"))
            .chain(directories)
            .collect()
    }

    /// The names of what changes, for the list of tasks.
    pub(crate) fn names(&self) -> String {
        let samba = self.samba.iter().flat_map(|plan| {
            let shares = plan.after.iter().chain(&plan.before);
            let shown = move |name: &String| {
                let mut shares = shares.clone();
                shares
                    .find(|s| key(&s.name) == *name)
                    .map(|s| s.name.clone())
            };
            let names: Vec<_> = plan.changes().keys().filter_map(shown).collect();
            names
        });
        let exports = self
            .exports
            .iter()
            .flat_map(|plan| plan.changes().into_keys());
        let names: BTreeSet<_> = samba.chain(exports).collect();
        let directories = self.directories.iter().map(|plan| plan.mountpoint.clone());
        let mut names: Vec<_> = match names.is_empty() {
            true => directories.collect(),
            false => names.into_iter().collect(),
        };
        let more = names.len().saturating_sub(3);
        names.truncate(3);
        match more {
            0 => names.join(", "),
            more => format!("{} and {more} more", names.join(", ")),
        }
    }

    /// The SMB shares that are new or changed.
    pub(crate) fn offered(&self) -> Vec<SmbShare> {
        let Some(plan) = &self.samba else {
            return Vec::new();
        };
        plan.changes().into_values().flatten().collect()
    }

    /// What was done, one line for each share.
    pub(crate) fn lines(&self) -> Vec<String> {
        let samba = self.samba.iter().flat_map(|plan| {
            let line = |(name, wanted): (String, Option<SmbShare>)| {
                let before = plan.before.iter().find(|share| key(&share.name) == name);
                let shown = wanted
                    .as_ref()
                    .or(before)
                    .map_or(&name, |share| &share.name);
                let what = past(before.is_some(), wanted.is_some());
                format!("SMB share {shown} {what}.")
            };
            plan.changes().into_iter().map(line).collect::<Vec<_>>()
        });
        let exports = self.exports.iter().flat_map(|plan| {
            let line = |(path, wanted): (String, Option<Offer>)| {
                let before = plan.before.iter().any(|export| export.path == path);
                format!("NFS export {path} {}.", past(before, wanted.is_some()))
            };
            plan.changes().into_iter().map(line).collect::<Vec<_>>()
        });
        let directories = self.directories.iter();
        let directories = directories.map(|plan| {
            format!(
                "Permissions of {} changed. Files that were there keep theirs.",
                plan.mountpoint
            )
        });
        samba.chain(exports).chain(directories).collect()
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
        // After a refusal the result says what is missing; the shares wait for nothing more.
        if completed + self.directories.len() < self.parts().len() {
            applied.directories.clear();
        }
        draft.applied(&applied);
    }
}

/// Plan the whole draft with the host it was read from.
pub(crate) async fn review(
    runner: &impl Runner,
    draft: Wanted,
) -> Result<(Reviewed, Host), Refusal> {
    let host = Host::read(runner).await?;
    Ok((host.plan(runner, draft).await?, host))
}

/// The permissions that let in whom `shares` name, if someone is missing and nothing is odd.
fn proposal<'a>(
    accounts: &Accounts,
    now: &Permissions,
    shares: impl IntoIterator<Item = &'a SmbShare>,
) -> Option<Permissions> {
    let mut after = now.clone();
    for share in shares {
        after = accounts.letting_in(share, &after).unwrap_or(after);
    }
    (after != *now).then_some(after)
}

impl Host {
    /// Plan the whole draft with the permissions that its shares need.
    pub(crate) async fn plan(
        &self,
        runner: &impl Runner,
        draft: Wanted,
    ) -> Result<Reviewed, Refusal> {
        let mut directories = Vec::new();
        if !draft.directories.is_empty() {
            let accounts = Accounts::read(runner).await;
            for path in &draft.directories {
                directories.extend(self.letting_in(runner, &accounts, &draft, path).await);
            }
        }
        self.review(draft, directories)
    }

    /// The change of the directory at `path` that lets in whom its Samba shares name, or `None`
    /// if nobody is missing or Zino cannot tell.
    pub(crate) async fn letting_in(
        &self,
        runner: &impl Runner,
        accounts: &Accounts,
        draft: &Wanted,
        path: &str,
    ) -> Option<Directory> {
        let (name, _) = self.dataset_at(path)?;
        let (mountpoint, guid) = self.mounted(name).ok()?;
        let now = runner.permissions(mountpoint.clone()).await.ok()?;
        let shares = drafted_smb(draft, self);
        let shares = shares.values().filter(|share| share.path == path);
        let after = proposal(accounts, &now, shares)?;
        let target = Target {
            name: name.into(),
            guid: guid.to_string(),
        };
        change(runner, (target, mountpoint, now), after).await.ok()
    }

    /// Plan the whole draft.
    pub(crate) fn review(
        &self,
        draft: Wanted,
        directories: Vec<Directory>,
    ) -> Result<Reviewed, Refusal> {
        let samba = match draft.samba.is_empty() {
            true => None,
            false => self.samba(&draft.samba)?,
        };
        let exports = match draft.exports.is_empty() {
            true => None,
            false => self.exports(&draft.exports)?,
        };
        if samba.is_none() && exports.is_none() && directories.is_empty() {
            return Err(refuse(
                Refused::Conflict,
                "The shares are already like this. Nothing was planned.".into(),
            ));
        }
        Ok(Reviewed {
            samba,
            exports,
            directories,
            draft,
        })
    }
}

/// Who uses Zino's Samba shares now, or `None` if nobody could tell.
pub(crate) async fn connections(socket: &Path) -> Option<BTreeSet<Connection>> {
    let request = ShareRequest::new(ShareOp::Connections);
    match helper::call(socket, &request).await.ok()?.evidence {
        Payload::Connections(used) => Some(used),
        _ => None,
    }
}

/// How the NFS server runs and who is connected, also from a helper that changes nothing.
pub(crate) async fn nfs_server(socket: Option<&Path>) -> Result<NfsServer, Access> {
    let request = ShareRequest::new(ShareOp::NfsServer);
    let reply = helper::call(socket.ok_or(Access::ServeReadOnly)?, &request).await?;
    reply.result.map_err(Access::Refused)?;
    match reply.evidence {
        Payload::NfsServer(server) => Ok(server),
        _ => Err(Access::NoAnswer),
    }
}

/// New settings of the NFS server against its files and what it runs with.
pub(crate) async fn nfs_settings(
    runner: &impl Runner,
    socket: &Path,
    wanted: NfsSettings,
) -> Result<(NfsSettingsPlan, NfsServer), Problem> {
    let server = nfs_server(Some(socket)).await.map_err(Problem::Access)?;
    let files = runner.share_files().await;
    let refusal = match NfsSettingsPlan::inspect(&files, &server.settings, wanted) {
        Ok(plan) => return Ok((plan, server)),
        Err(share::Refused::Read(error)) => read_failed("the settings of the NFS server", error),
        Err(share::Refused::Foreign) => refuse(
            Refused::Conflict,
            format!(
                "{OWN_NFS_CONF} was changed by hand, so Zino leaves it alone. Move its lines to another file in {NFS_CONF_DIR} first. Nothing was planned."
            ),
        ),
        Err(share::Refused::Wanted(why)) => {
            refuse(Refused::Invalid, format!("{why} Nothing was planned."))
        }
        Err(share::Refused::Unchanged | share::Refused::NotIncluded) => refuse(
            Refused::Invalid,
            "The NFS server already runs like this. Nothing was planned.".into(),
        ),
    };
    Err(Problem::Planning(refusal))
}

/// What a restart of the NFS server changes besides interrupting its clients.
pub(crate) async fn restart_nfs(runner: &impl Runner) -> Result<NfsRestart, Refusal> {
    let files = runner.share_files().await;
    let plan = NfsRestart::inspect(&files).map_err(|e| read_failed("the NFS exports", e))?;
    plan.ok_or_else(|| {
        let text = "The NFS server is not running. Nothing was planned.";
        refuse(Refused::Conflict, text.into())
    })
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

/// The change of the top directory of `dataset` that lets in whom `share` names, apart from
/// the draft.
pub(crate) async fn directory_for(
    runner: &impl Runner,
    dataset: &str,
    share: &SmbShare,
) -> Option<Directory> {
    let accounts = Accounts::read(runner).await;
    let top = top(runner, dataset).await.ok()?;
    let after = proposal(&accounts, &top.2, [share])?;
    change(runner, top, after).await.ok()
}

pub(crate) async fn directory(
    runner: &impl Runner,
    dataset: &str,
    after: Permissions,
) -> Result<Directory, Refusal> {
    change(runner, top(runner, dataset).await?, after).await
}

async fn change(
    runner: &impl Runner,
    (target, mountpoint, before): (Target, String, Permissions),
    mut after: Permissions,
) -> Result<Directory, Refusal> {
    // The form does not show the sticky bit, so it stays.
    after.owner.mode |= before.owner.mode & 0o1000;
    let enable = match after.acl {
        None => Vec::new(),
        Some(_) => {
            let types = runner.run(Query::AclTypes(target.name.clone())).await;
            dataset::without_acls(types.capture(), &target.name)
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
        let planning = Problem::Planning;
        let same = match self {
            Self::Account(plan, _) => account(runner, Some(socket), &plan.name, plan.action)
                .await
                .map(|(now, _)| now == *plan),
            Self::People(plan) => {
                let group = plan.group.as_ref().map(|(name, _)| name.as_str());
                let now = people(runner, Some(socket), plan.action, &plan.name, group).await;
                now.map(|now| now == *plan)
            }
            Self::NfsSettings(plan) => {
                let now = nfs_settings(runner, socket, plan.after.clone()).await;
                now.map(|(now, _)| now == *plan)
            }
            Self::Shares(plan) => {
                let now = review(runner, plan.draft.clone()).await.map_err(planning);
                now.map(|(now, _)| now == *plan)
            }
            Self::RestartNfs(plan) => {
                let now = restart_nfs(runner).await.map_err(planning);
                now.map(|now| now == *plan)
            }
            Self::Directory(plan, _) => {
                let now = directory(runner, &plan.dataset.name, plan.after.clone()).await;
                now.map_err(planning).map(|now| now == *plan)
            }
        };
        match same {
            Ok(true) => Ok(()),
            Ok(false) => Err((Problem::Changed(None), None)),
            Err(Problem::Planning(refusal)) => Err((Problem::Changed(Some(refusal)), None)),
            Err(problem) => Err((problem, None)),
        }
    }

    fn requests(&self, passphrase: Option<Passphrase>) -> Vec<ShareRequest> {
        let ops = match self {
            Self::Shares(plan) => {
                let samba = plan.samba.clone().map(ShareOp::Samba);
                let exports = plan.exports.clone().map(ShareOp::Exports);
                let directories = plan.directories.iter().cloned();
                let directories = directories.map(|plan| ShareOp::Directory(Box::new(plan)));
                samba
                    .into_iter()
                    .chain(exports)
                    .chain(directories)
                    .collect()
            }
            Self::Directory(plan, _) => vec![ShareOp::Directory(Box::new(plan.clone()))],
            Self::Account(plan, _) => vec![ShareOp::SmbUser(WithPassphrase {
                plan: plan.clone(),
                passphrase,
            })],
            Self::People(plan) => vec![ShareOp::People(plan.clone())],
            Self::NfsSettings(plan) => vec![ShareOp::NfsSettings(plan.clone())],
            Self::RestartNfs(plan) => vec![ShareOp::RestartNfs(plan.clone())],
        };
        ops.into_iter().map(ShareRequest::new).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            ..SmbShare::default()
        };
        let draft = Draft::default();
        let reviewed = Wanted {
            samba: SmbChanges::from([("media".into(), Some(share(false))), ("old".into(), None)]),
            exports: Changes::from([
                ("/srv".into(), Some(export(false).into())),
                ("/opt".into(), None),
            ]),
            directories: BTreeSet::from(["/srv".into()]),
        };
        let mut wanted = reviewed.clone();
        wanted.samba.insert("media".into(), Some(share(true)));
        wanted
            .exports
            .insert("/srv".into(), Some(export(true).into()));
        *locked(&draft.0) = wanted.clone();
        draft.applied(&reviewed);
        wanted.samba.remove("old");
        wanted.exports.remove("/opt");
        wanted.directories.clear();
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
        // Only a share whose dataset is gone leaves the draft.
        let share = |path: &str| {
            let path = path.to_owned();
            Some(SmbShare {
                name: path.clone(),
                path,
                ..SmbShare::default()
            })
        };
        let draft = Draft::default();
        locked(&draft.0).samba = ["/srv/off", "/srv/gone"]
            .map(|p| (p.into(), share(p)))
            .into();
        assert_eq!(draft.without_gone(&host), ["SMB share /srv/gone"]);
        assert_eq!(draft.len(), 1);
        draft.touched("alex");
        assert_eq!(draft.people(), ["alex"]);
        draft.forget(EntryKind::Smb, "/srv/off");
        draft.touched("alex");
        assert_eq!((draft.len(), draft.people().len()), (0, 0));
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
