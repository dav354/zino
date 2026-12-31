//! The forms for shares and for the owner of a top directory.

use std::collections::BTreeMap;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::{Choice, Problem, listed};
use super::nav::{Branch, nav};
use super::{Frame, Step, page};
use crate::workflow::accounts::{Accounts, access_name};
use crate::workflow::sharing::{Wishes, fresh};
use zino_core::accounts::Names;
use zino_core::acl::{Acl, Permissions, bits};
use zino_core::change::Owner;
use zino_core::dataset::Snapshots;
use zino_core::discovery::Discovery;
use zino_core::share::{
    Access, Export, Offer, Removal, SAMBA, Servers, SmbShare, Takeover, Versions,
};

/// A box to tick with its consequence.
struct Check {
    name: &'static str,
    label: &'static str,
    hint: String,
    on: bool,
}

/// What taking over a share from something else means.
struct Foreign {
    /// Each lost setting with what ends.
    lost: Vec<(String, String)>,
    protects: bool,
    /// What to do, and the text for it.
    remove: Vec<(String, String)>,
}

impl<T> From<Takeover<T>> for Foreign {
    fn from(takeover: Takeover<T>) -> Self {
        let remove = takeover.remove.into_iter().map(|removal| match removal {
            Removal::Lines { file, lines } => (format!("Remove from {file}:"), lines.join("\n")),
            Removal::Section(name) => (
                format!(
                    "Remove this section with all its lines from {SAMBA} or a file it includes:"
                ),
                format!("[{name}]"),
            ),
            Removal::Property { command, below } if below.is_empty() => ("Run:".into(), command),
            Removal::Property { command, below } => (
                format!(
                    "Run this. It also ends the share of these filesystems if they inherit it: {}.",
                    below.join(", ")
                ),
                command,
            ),
        });
        Self {
            protects: takeover.lost.iter().any(|lost| lost.protects),
            remove: remove.collect(),
            lost: takeover
                .lost
                .into_iter()
                .map(|lost| (lost.setting, lost.effect))
                .collect(),
        }
    }
}

/// Two values of an option under their real names.
struct Pair {
    name: &'static str,
    label: &'static str,
    choices: Vec<Choice>,
    hint: String,
}

fn pair(on: bool, off_label: &str, on_label: &str) -> Vec<Choice> {
    let options = [("off", off_label), ("on", on_label)];
    let options = options.map(|(value, label)| (value.to_owned(), label.to_owned()));
    listed(if on { "on" } else { "off" }, options.into())
}

pub(crate) struct ExportForm {
    dataset: String,
    path: String,
    pub(super) write: String,
    pub(super) read: String,
    options: Vec<Pair>,
    foreign: Option<Foreign>,
    problem: Option<Problem>,
}

impl ExportForm {
    pub(crate) fn new(
        dataset: &str,
        offer: &Offer,
        below: &[&str],
        foreign: Option<Takeover<Export>>,
        problem: Option<Problem>,
    ) -> Self {
        let export = &offer.export;
        let clients = |write| {
            let clients = export.clients.iter().filter(|c: &&Access| c.write == write);
            let names: Vec<_> = clients.map(|client| client.who.as_str()).collect();
            names.join("\n")
        };
        let descendants = match below {
            [] => "Nothing is mounted below it now.".into(),
            below => format!(
                "Without `crossmnt`, clients see {} as empty.",
                below.join(", ")
            ),
        };
        Self {
            dataset: dataset.into(),
            path: export.path.clone(),
            write: clients(true),
            read: clients(false),
            options: vec![
                Pair {
                    name: "asynchronous",
                    label: "Writes",
                    choices: pair(
                        export.asynchronous,
                        "sync: confirmed once they are stored",
                        "async: confirmed before they are stored",
                    ),
                    hint: "`async` is faster, but when the power fails, data is lost that clients believe to be safe.".into(),
                },
                Pair {
                    name: "trust_root",
                    label: "Root on clients",
                    choices: pair(
                        export.trust_root,
                        "root_squash: counts as nobody",
                        "no_root_squash: counts as root of this host",
                    ),
                    hint: "With `no_root_squash`, root on a client can read and change every file.".into(),
                },
                Pair {
                    name: "descendants",
                    label: "Filesystems below",
                    choices: pair(
                        export.descendants,
                        "nocrossmnt: not included",
                        "crossmnt: included",
                    ),
                    hint: descendants,
                },
                Pair {
                    name: "programs",
                    label: "setuid, devices",
                    choices: pair(
                        offer.programs,
                        "off: setuid programs and device files do nothing",
                        "on: they work, on this host too",
                    ),
                    hint: "Properties of the dataset. With `on`, clients can leave programs that run on this host with the rights of another account.".into(),
                },
            ],
            foreign: foreign.map(Foreign::from),
            problem,
        }
    }
}

pub(super) struct AccountRow {
    pub(super) who: String,
    pub(super) label: String,
    pub(super) rights: Vec<Choice>,
}

pub(crate) struct SmbForm {
    dataset: String,
    /// The name before the change; empty for a new share.
    share: String,
    pub(super) name: String,
    path: String,
    pub(super) accounts: Vec<AccountRow>,
    pub(super) guests: Vec<Choice>,
    versions: Vec<Choice>,
    versions_hint: String,
    mac: Check,
    time_machine: String,
    pub(super) grant: bool,
    foreign: Option<Foreign>,
    problem: Option<Problem>,
}

impl SmbForm {
    pub(crate) fn new(
        dataset: &str,
        former: &str,
        share: &SmbShare,
        accounts: &Accounts,
        foreign: Option<Takeover<SmbShare>>,
        problem: Option<Problem>,
    ) -> Self {
        let people = |names: &Names| {
            let ids = names.people().into_iter().filter(|id| *id != 0);
            let names = ids.filter_map(|id| names.name(id).map(str::to_owned));
            names.collect::<Vec<_>>()
        };
        let mut offered = people(&accounts.users);
        // The group that only holds its own account says nothing new.
        let groups = people(&accounts.groups).into_iter();
        let groups: Vec<_> = groups.filter(|name| !offered.contains(name)).collect();
        offered.extend(groups.into_iter().map(|name| format!("@{name}")));
        for access in &share.accounts {
            if !offered.contains(&access.who) {
                offered.push(access.who.clone());
            }
        }
        let row = |who: String| {
            let now = share.accounts.iter().find(|access| access.who == who);
            let now = now.map_or("none", |a| if a.write { "write" } else { "read" });
            AccountRow {
                label: match who.strip_prefix('@') {
                    Some(group) => format!("Group {group}"),
                    None => who.clone(),
                },
                rights: listed(now, rights()),
                who,
            }
        };
        Self {
            dataset: dataset.into(),
            share: former.into(),
            name: share.name.clone(),
            path: share.path.clone(),
            accounts: offered.into_iter().map(row).collect(),
            guests: listed(
                share
                    .guests
                    .map_or("none", |w| if w { "write" } else { "read" }),
                [
                    ("write", "yes, read and write"),
                    ("read", "yes, read"),
                    ("none", "no"),
                ]
                .map(|(value, label)| (value.to_owned(), label.to_owned()))
                .into(),
            ),
            versions: Vec::new(),
            versions_hint: String::new(),
            mac: Check {
                name: "mac",
                label: "fruit",
                hint: "The options for Mac clients: `catia fruit streams_xattr`, in all shares of Zino together.".into(),
                on: share.mac,
            },
            time_machine: match share.time_machine {
                None | Some(0) => String::new(),
                Some(limit) => limit.to_string(),
            },
            grant: true,
            foreign: foreign.map(Foreign::from),
            problem,
        }
    }

    pub(crate) fn with_grant(mut self, grant: bool) -> Self {
        self.grant = grant;
        self
    }

    /// Offer the patterns among these snapshots, and the one in use.
    pub(crate) fn with_versions(
        mut self,
        share: &SmbShare,
        snapshots: &Snapshots,
        below: &[&str],
    ) -> Self {
        let all = snapshots.len();
        let mut found = Versions::find(snapshots);
        let timeless = all - found.iter().map(|(_, count)| count).sum::<usize>();
        if let Some(now) = &share.versions
            && !found.iter().any(|(pattern, _)| pattern == now)
        {
            found.push((now.clone(), 0));
        }
        let value = |versions: &Versions| {
            let clock = if versions.local { "local" } else { "utc" };
            format!("{clock}:{}", versions.format)
        };
        let mut options = vec![(String::new(), "off".into())];
        options.extend(found.iter().map(|(pattern, count)| {
            let label = format!("{}, {count} of {all} snapshots", pattern.format);
            (value(pattern), label)
        }));
        let now = share.versions.as_ref().map(value).unwrap_or_default();
        self.versions = listed(&now, options);
        let mut hint = String::from(
            "Previous Versions in Windows. Every reader then also sees deleted files.",
        );
        if timeless > 0 {
            hint += &format!(" Without a time in their name, {timeless} never appear.");
        }
        if !below.is_empty() {
            hint += &format!(" Files in {} do not open.", below.join(", "));
        }
        self.versions_hint = hint;
        self
    }
}

#[derive(Template)]
#[template(path = "smb.html")]
struct SmbPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    form: SmbForm,
}

pub(crate) fn smb(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    form: SmbForm,
) -> Response {
    let page_data = SmbPage {
        nav: nav(found, Some(&form.dataset), false),
        step: Some(Step::Configure),
        form,
        frame,
    };
    page(status, &page_data)
}

#[derive(Template)]
#[template(path = "export.html")]
struct ExportPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    form: ExportForm,
}

pub(crate) fn export(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    form: ExportForm,
) -> Response {
    let page_data = ExportPage {
        nav: nav(found, Some(&form.dataset), false),
        step: Some(Step::Configure),
        form,
        frame,
    };
    page(status, &page_data)
}

pub(crate) struct DirectoryForm {
    dataset: String,
    path: String,
    now: String,
    pub(super) owner: Vec<Choice>,
    pub(super) group: Vec<Choice>,
    pub(super) rights: [(&'static str, &'static str, Vec<Choice>); 2],
    /// Accounts and groups with an entry of their own, or without one yet.
    pub(super) entries: Vec<AccountRow>,
    pub(super) keep_group: bool,
    problem: Option<Problem>,
}

/// Root and people, and whoever has it now.
fn people(names: &Names, chosen: u32) -> Vec<Choice> {
    let mut ids = names.people();
    if !ids.contains(&chosen) {
        ids.push(chosen);
    }
    let options = ids.into_iter().map(|id| (id.to_string(), names.label(id)));
    listed(&chosen.to_string(), options.collect())
}

/// What a form sends for these permissions. Uncommon ones stay a number.
fn right(permissions: u8) -> String {
    match permissions {
        7 => "write".into(),
        5 => "read".into(),
        0 => "none".into(),
        other => other.to_string(),
    }
}

fn choices(permissions: u8) -> Vec<Choice> {
    let chosen = right(permissions);
    let mut options = rights();
    if !options.iter().any(|(value, _)| *value == chosen) {
        options.push((chosen.clone(), access_name(permissions)));
    }
    listed(&chosen, options)
}

/// People or groups for an entry of their own, and those that have one.
fn entries(
    kind: &str,
    names: &Names,
    private: &Names,
    now: Option<&BTreeMap<u32, u8>>,
    acl: Option<&Acl>,
) -> Vec<AccountRow> {
    let known = |id: &u32| now.is_some_and(|now| now.contains_key(id));
    let mut ids = names.people();
    // Root needs none, and a group that only holds its own account says nothing new.
    ids.retain(|id| {
        let own = names
            .name(*id)
            .is_some_and(|name| private.person(name).is_some());
        known(id) || *id != 0 && !own
    });
    let further = now.into_iter().flat_map(BTreeMap::keys);
    let further: Vec<_> = further.filter(|id| !ids.contains(id)).copied().collect();
    ids.extend(further);
    let row = |id: u32| {
        let bits = now.and_then(|now| now.get(&id));
        // What the mask leaves, because the new mask takes nothing away.
        let bits = bits.map(|bits| acl.map_or(*bits, |acl| acl.effective(*bits)));
        let mut rights = bits.map_or_else(|| listed("", rights()), choices);
        rights.insert(
            0,
            Choice {
                value: String::new(),
                label: "no entry".into(),
                selected: bits.is_none(),
            },
        );
        let label = names.label(id);
        AccountRow {
            who: format!("{kind}:{id}"),
            label: match kind {
                "group" => format!("Group {label}"),
                _ => label,
            },
            rights,
        }
    };
    ids.into_iter().map(row).collect()
}

fn rights() -> Vec<(String, String)> {
    let options = [
        ("write", "read and write"),
        ("read", "read"),
        ("none", "no access"),
    ];
    let options = options.map(|(value, label)| (value.to_owned(), label.to_owned()));
    options.into()
}

impl DirectoryForm {
    pub(crate) fn new(
        dataset: &str,
        path: String,
        now: &Permissions,
        wanted: &Permissions,
        accounts: &Accounts,
        problem: Option<Problem>,
    ) -> Self {
        let Owner { uid, gid, mode } = wanted.owner;
        let acl = wanted.acl.as_ref();
        let group = acl.map_or(wanted.group(), |acl| acl.effective(acl.group));
        let (users, groups) = (&accounts.users, &accounts.groups);
        let mut offered = entries("user", users, &Names::default(), acl.map(|a| &a.users), acl);
        offered.extend(entries("group", groups, users, acl.map(|a| &a.groups), acl));
        Self {
            dataset: dataset.into(),
            path,
            now: accounts.describe(now),
            owner: people(users, uid),
            group: people(groups, gid),
            rights: [
                ("group_right", "Group may", choices(group)),
                ("others_right", "Others may", choices(bits(mode, 0))),
            ],
            entries: offered,
            keep_group: mode & 0o2000 != 0,
            problem,
        }
    }
}

#[derive(Template)]
#[template(path = "directory.html")]
struct DirectoryPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    form: DirectoryForm,
}

pub(crate) fn directory(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    form: DirectoryForm,
) -> Response {
    let page_data = DirectoryPage {
        nav: nav(found, Some(&form.dataset), false),
        step: Some(Step::Configure),
        form,
        frame,
    };
    page(status, &page_data)
}

/// The permissions and shares of a filesystem in the form that creates it.
pub(crate) struct Sharing {
    pub(super) permissions: DirectoryForm,
    /// Only with a Samba server.
    pub(super) smb: Option<SmbForm>,
    /// Only with an NFS server.
    pub(super) nfs: Option<ExportForm>,
    /// Whether something was asked for that the operator should see.
    pub(super) open: bool,
}

impl Sharing {
    pub(crate) fn new(servers: Servers, accounts: &Accounts, wishes: &Wishes) -> Self {
        let now = fresh();
        let wanted = wishes.permissions.as_ref().unwrap_or(&now);
        let permissions = DirectoryForm::new("", String::new(), &now, wanted, accounts, None);
        let share = wishes.smb.clone().unwrap_or_default();
        let smb = SmbForm::new("", "", &share, accounts, None, None).with_grant(wishes.grant);
        let export = wishes.nfs.clone().unwrap_or_else(|| Export {
            path: String::new(),
            clients: Vec::new(),
            asynchronous: false,
            trust_root: false,
            descendants: false,
        });
        let nfs = ExportForm::new("", &export.into(), &[], None, None);
        Self {
            permissions,
            smb: servers.smb.then_some(smb),
            nfs: servers.nfs.then_some(nfs),
            open: wishes.any(),
        }
    }
}

/// Ask before all files get the permissions of their top directory.
#[derive(Template)]
#[template(path = "existing.html")]
struct ExistingPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    back_href: String,
    dataset: &'a str,
}

pub(crate) fn existing(found: &Discovery, mut frame: Frame<'_>, dataset: &str) -> Response {
    frame.path = super::href("/changes/permissions?dataset=", dataset);
    let page_data = ExistingPage {
        nav: nav(found, Some(dataset), false),
        step: Some(Step::Configure),
        back_href: super::href("/datasets/", dataset),
        dataset,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_property_to_turn_off_names_the_filesystems_that_inherit_it() {
        let step = |below: &[&str]| {
            let foreign = Foreign::from(Takeover {
                share: (),
                lost: Vec::new(),
                remove: vec![Removal::Property {
                    command: "zfs set sharenfs=off tank".into(),
                    below: below.iter().map(|name| (*name).into()).collect(),
                }],
            });
            let [(text, command)] = &foreign.remove[..] else {
                panic!("one step")
            };
            assert_eq!(command, "zfs set sharenfs=off tank");
            text.clone()
        };
        assert_eq!(step(&[]), "Run:");
        assert!(step(&["tank/a", "tank/b"]).ends_with("inherit it: tank/a, tank/b."));
    }
}
