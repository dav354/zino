//! The shares of the host, and those of one dataset.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::dataset::Tab;
use super::nav::{Branch, State, nav};
use super::{Frame, href, notice, page, unreadable};
use crate::messages::{Kind, problem};
use crate::workflow::Access;
use zino_core::accounts::Names;
use zino_core::acl::{Acl, ENTER, Permissions, READ, WRITE, bits};
use zino_core::change::Owner;
use zino_core::discovery::Discovery;
use zino_core::reason::Reason;
use zino_core::share::{self, Origin, Protocol, Servers, Share, Shares, SmbAccounts};

struct Row {
    path: String,
    protocol: &'static str,
    /// Exports have none beside their path.
    name: String,
    /// The dataset and its tab with the shares.
    dataset: Option<(String, String)>,
    access: String,
    origin: String,
    state: State,
    edit: Option<String>,
    remove: Option<Remove>,
}

/// The form that ends a share: where it goes, and its one field.
struct Remove {
    action: &'static str,
    field: &'static str,
    value: String,
}

/// The table, whose column for the dataset is left out on its own page.
#[derive(Template)]
#[template(path = "shares-table.html")]
pub(super) struct Table {
    rows: Vec<Row>,
    notes: Vec<String>,
    datasets: bool,
    /// Whether any row can change.
    changes: bool,
    empty: &'static str,
    /// New shares and the owner of the top directory, for the page of a dataset.
    smb: Option<String>,
    export: Option<String>,
    directory: Option<String>,
    /// Why nothing can change here.
    denied: Option<String>,
}

fn origin(share: &Share) -> String {
    match (share.origin, &share.file, share.protocol) {
        (Origin::Managed, ..) => "Zino".into(),
        (Origin::Edited, ..) => "Zino, changed by hand".into(),
        (Origin::OpenZfs, _, Protocol::Nfs) => "sharenfs".into(),
        (Origin::OpenZfs, _, Protocol::Smb) => "sharesmb".into(),
        (Origin::External, Some(file), _) => file.clone(),
        (Origin::External, None, Protocol::Smb) => "smb.conf".into(),
        (Origin::External, None, Protocol::Nfs) => "exportfs".into(),
        (Origin::Conflict, Some(file), _) => format!("Conflict, {file} and another file"),
        (Origin::Conflict, None, _) => "Conflict, Zino and another file".into(),
    }
}

fn state(share: &Share) -> State {
    let unmounted = matches!(share.dataset, Some((_, false)));
    let (text, class) = match share.state {
        share::State::Inactive => ("Not active", "off"),
        share::State::Unknown => ("Unknown", "off"),
        // Clients would see and fill the directory below the mountpoint.
        _ if unmounted && !share.guarded => ("Not mounted, directory exposed", "bad"),
        _ if unmounted => ("Not mounted", "warn"),
        share::State::Active => ("Active", "ok"),
        share::State::Unsaved => ("Active until a restart", "warn"),
    };
    State {
        text: text.into(),
        class,
    }
}

fn access(share: &Share) -> String {
    if share.access.is_empty() {
        return "unknown".into();
    }
    let access = share.access.iter().map(|access| {
        let who = match access.who.as_str() {
            "*" => "any host",
            "%S" => "their owner",
            who => who,
        };
        format!("{who} ({})", if access.write { "write" } else { "read" })
    });
    access.collect::<Vec<_>>().join(", ")
}

impl Table {
    /// Every share, or those of `dataset`.
    pub(super) fn new(
        shares: &Shares,
        dataset: Option<&str>,
        servers: Servers,
        change: &Result<(), String>,
    ) -> Self {
        let wanted = |share: &&Share| {
            let holder = share.dataset.as_ref().map(|(name, _)| name.as_str());
            dataset.is_none() || holder == dataset
        };
        let managed = |share: &Share| change.is_ok() && share.origin == Origin::Managed;
        let rows = shares.shares.iter().filter(wanted).map(|share| Row {
            path: match (share.path.as_str(), share.name.as_str()) {
                // Samba gives everyone their own.
                ("", "homes") => "home directories".into(),
                (path, _) => path.into(),
            },
            protocol: match share.protocol {
                Protocol::Smb => "SMB",
                Protocol::Nfs => "NFS",
            },
            name: match share.protocol {
                Protocol::Smb => share.name.clone(),
                Protocol::Nfs => String::new(),
            },
            dataset: share
                .dataset
                .as_ref()
                .map(|(name, _)| (name.clone(), Tab::Sharing.href(name))),
            access: access(share),
            origin: origin(share),
            state: state(share),
            edit: managed(share)
                .then_some(share.dataset.as_ref())
                .flatten()
                .filter(|(_, mounted)| *mounted)
                .map(|(name, _)| match share.protocol {
                    Protocol::Nfs => href("/shares/export?dataset=", name),
                    Protocol::Smb => {
                        let form = href("/shares/smb?dataset=", name);
                        form + &href("&share=", &share.name)
                    }
                }),
            remove: managed(share).then(|| match share.protocol {
                Protocol::Nfs => Remove {
                    action: "/shares/remove",
                    field: "path",
                    value: share.path.clone(),
                },
                Protocol::Smb => Remove {
                    action: "/shares/smb/remove",
                    field: "share",
                    value: share.name.clone(),
                },
            }),
        });
        let rows: Vec<_> = rows.collect();
        // One of each kind is enough; it can change.
        let new = |installed: bool, protocol: &str, form: &str| {
            dataset
                .filter(|_| installed && change.is_ok())
                .filter(|_| rows.iter().all(|row| row.protocol != protocol))
                .map(|name| href(form, name))
        };
        let notes = shares.errors.iter();
        Self {
            changes: rows.iter().any(|row| row.remove.is_some()),
            smb: new(servers.smb, "SMB", "/shares/smb?dataset="),
            export: new(servers.nfs, "NFS", "/shares/export?dataset="),
            directory: dataset
                .filter(|_| change.is_ok())
                .map(|name| href("/shares/directory?dataset=", name)),
            denied: change.as_ref().err().cloned(),
            rows,
            notes: notes
                .map(|(what, error)| unreadable(what, *error))
                .collect(),
            datasets: dataset.is_none(),
            empty: match dataset {
                _ if !shares.errors.is_empty() => "No other shares were found.",
                None => "This host shares nothing.",
                Some(_) => "This dataset is not shared.",
            },
        }
    }
}

/// Who may use the files of a filesystem, as its top directory says.
pub(crate) struct PermissionRow {
    pub(super) who: String,
    pub(super) access: String,
    pub(super) limited: bool,
}

fn rights(bits: u8) -> String {
    match bits {
        0 => "no access".into(),
        5 => "read".into(),
        7 => "read and write".into(),
        // Without the right to enter, the others are worth little.
        _ => [(READ, 'r'), (WRITE, 'w'), (ENTER, 'x')]
            .map(|(bit, letter)| if bits & bit == 0 { '-' } else { letter })
            .iter()
            .collect(),
    }
}

/// In the order in which the kernel asks.
pub(crate) fn permissions(
    found: &Permissions,
    users: &Names,
    groups: &Names,
) -> Vec<PermissionRow> {
    let Owner { uid, gid, mode } = found.owner;
    let plain = Acl {
        group: bits(mode, 3),
        ..Acl::default()
    };
    let acl = found.acl.as_ref().unwrap_or(&plain);
    let row = |who, bits| PermissionRow {
        who,
        access: rights(bits),
        limited: false,
    };
    let masked = |who, bits| PermissionRow {
        limited: acl.effective(bits) != bits,
        ..row(who, acl.effective(bits))
    };
    let user = |(id, bits): (&u32, &u8)| masked(users.label(*id), *bits);
    let group = |(id, bits): (&u32, &u8)| masked(format!("Group {}", groups.label(*id)), *bits);
    let mut rows = vec![row(format!("Owner {}", users.label(uid)), bits(mode, 6))];
    rows.extend(acl.users.iter().map(user));
    rows.push(masked(format!("Group {}", groups.label(gid)), acl.group));
    rows.extend(acl.groups.iter().map(group));
    rows.push(row("Everyone else".into(), bits(mode, 0)));
    rows
}

#[derive(Template)]
#[template(path = "shares.html")]
struct SharesPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    shares: Table,
    accounts: Option<Accounts>,
}

/// Who can sign in over SMB.
pub(crate) struct Accounts {
    rows: Vec<AccountRow>,
    /// Whether the helper may change them.
    changes: bool,
    note: Option<String>,
}

struct AccountRow {
    name: String,
    state: State,
    /// Changes besides the password, by their name in the form.
    more: Vec<(&'static str, &'static str)>,
}

impl Accounts {
    pub(crate) fn new(people: &[&str], known: Result<SmbAccounts, String>) -> Self {
        let known = match known {
            Ok(known) => known,
            Err(note) => {
                return Self {
                    rows: Vec::new(),
                    changes: false,
                    note: Some(note),
                };
            }
        };
        let row = |name: &&str| {
            let (text, class, more) = match known.entries.get(*name) {
                Some(true) => (
                    "Active",
                    "ok",
                    [("disable", "Disable"), ("remove", "Remove")].into(),
                ),
                Some(false) => (
                    "Disabled",
                    "off",
                    [("enable", "Enable"), ("remove", "Remove")].into(),
                ),
                None => ("No password", "off", Vec::new()),
            };
            AccountRow {
                name: (*name).into(),
                state: State {
                    text: text.into(),
                    class,
                },
                more,
            }
        };
        let missing = Access::Refused(Reason::AccountsNotGranted);
        Self {
            rows: people.iter().map(row).collect(),
            changes: known.changes,
            note: (!known.changes).then(|| problem::access(&missing, Kind::Accounts, "")),
        }
    }
}

pub(crate) fn shares(
    found: &Discovery,
    frame: Frame<'_>,
    shares: &Shares,
    access: &Result<(), String>,
    accounts: Option<Accounts>,
) -> Response {
    if !found.servers.any() {
        let message = "Neither Samba nor an NFS server is installed.".into();
        return notice(
            found,
            frame,
            StatusCode::NOT_FOUND,
            "No shares".into(),
            message,
        );
    }
    let page_data = SharesPage {
        nav: nav(found, None, false),
        shares: Table::new(shares, None, found.servers, access),
        accounts,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_without_its_filesystem_never_looks_active() {
        let shown = |saved, guarded, mounted| {
            state(&Share {
                protocol: Protocol::Nfs,
                name: "/srv".into(),
                path: "/srv".into(),
                access: Vec::new(),
                origin: Origin::Managed,
                file: None,
                state: saved,
                guarded,
                dataset: Some(("tank".into(), mounted)),
            })
            .text
        };
        use share::State::{Active, Inactive};
        assert_eq!(shown(Active, true, true), "Active");
        assert_eq!(shown(Active, true, false), "Not mounted");
        assert_eq!(
            shown(Active, false, false),
            "Not mounted, directory exposed"
        );
        assert_eq!(shown(Inactive, false, false), "Not active");
    }
}
