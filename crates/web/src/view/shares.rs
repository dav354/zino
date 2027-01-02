//! The shares of the host, and those of one dataset.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::attention::{Problem, Trouble};
use super::dataset::Tab;
use super::nav::{Branch, State, nav};
use super::{Frame, Step, href, notice, page, unreadable};
use crate::workflow::accounts::{Accounts, access_name};
use zino_core::acl::{Acl, Permissions, bits};
use zino_core::change::Owner;
use zino_core::discovery::Discovery;
use zino_core::seen::Missing;
use zino_core::share::{self, Origin, Protocol, Servers, Share, Shares};

struct Row {
    path: String,
    protocol: &'static str,
    /// Exports have none beside their path.
    name: String,
    /// What a client opens, for Windows and for the others.
    addresses: Vec<String>,
    /// The dataset and its tab with the shares.
    dataset: Option<(String, String)>,
    access: String,
    origin: String,
    state: State,
    edit: Option<String>,
    /// The form with what something else defines.
    take: Option<String>,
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
    /// The name of the section and its shares.
    groups: Vec<(&'static str, Vec<Row>)>,
    /// Shares that need attention, first and in words.
    problems: Vec<Problem>,
    notes: Vec<String>,
    datasets: bool,
    /// Whether any row can change.
    changes: bool,
    empty: &'static str,
    /// New shares and the owner of the top directory, for the page of a dataset.
    smb: Option<String>,
    export: Option<String>,
    directory: Option<String>,
    /// Its permissions for all files.
    existing: Option<String>,
    /// Why nothing can change here.
    denied: Option<String>,
    /// Whom the permissions keep out of a share.
    warnings: Vec<String>,
}

/// What a table of shares needs to know besides them.
pub(super) struct Around<'a> {
    /// Only the shares of this dataset.
    pub(super) dataset: Option<&'a str>,
    pub(super) servers: Servers,
    pub(super) change: &'a Result<(), String>,
    /// Whether the helper may change the shares of a dataset.
    pub(super) covers: &'a dyn Fn(&str) -> bool,
    /// See [`problems`], which only a list of all shares shows.
    pub(super) missing: Option<&'a [Missing]>,
    pub(super) host: &'a str,
}

/// What a client opens. A name with a space needs quotes nowhere, but a URL needs its code.
pub(crate) fn addresses(protocol: Protocol, host: &str, name: &str) -> Vec<String> {
    match protocol {
        Protocol::Smb => vec![
            format!(r"\\{host}\{name}"),
            href(&format!("smb://{host}/"), name),
        ],
        Protocol::Nfs => vec![format!("{host}:{name}")],
    }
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

/// Shares that clients cannot use as intended. Without the datasets nobody can tell
/// whether one is gone, and then `missing` is `None`. Else it may belong to a missing pool.
pub(super) fn problems(shares: &Shares, missing: Option<&[Missing]>) -> Vec<Problem> {
    let pools: Vec<_> = missing
        .into_iter()
        .flatten()
        .map(|pool| pool.name.as_str())
        .collect();
    let pools = match pools[..] {
        [] => "If its pool is missing, import it.".into(),
        [one] => format!("If it belongs to {one}, import that pool."),
        _ => format!(
            "If it belongs to one of the missing pools, import that: {}.",
            pools.join(", ")
        ),
    };
    let mut problems: Vec<Problem> = Vec::new();
    for share in &shares.shares {
        let of = match share.protocol {
            Protocol::Smb => format!("The SMB share {}", share.name),
            Protocol::Nfs => format!("The NFS export {}", share.path),
        };
        let class = state(share).class;
        let problem = match &share.dataset {
            _ if share.state == share::State::Inactive => continue,
            Some((name, false)) if matches!(class, "bad" | "warn") => Problem {
                trouble: Trouble::Share,
                key: format!("share:{class}:{name}"),
                title: format!("{name} is shared but not mounted"),
                text: match class {
                    "bad" => "Clients can see and fill the directory where the dataset belongs.",
                    _ => "Clients cannot reach its files until it is mounted.",
                }
                .into(),
                href: href("/datasets/", name),
                page: "dataset",
            },
            // Zino shares whole filesystems only.
            _ if missing.is_some() && share.origin == Origin::Managed && !share.whole => Problem {
                trouble: Trouble::Share,
                key: format!("lost:{of}"),
                title: format!("{of} has lost its dataset"),
                text: format!(
                    "No dataset belongs at {} now. {pools} Remove the share only if the dataset is gone for good.",
                    share.path
                ),
                href: "/shares".into(),
                page: "shares",
            },
            _ => continue,
        };
        // Both servers can share the same dataset.
        if problems.iter().all(|other| other.title != problem.title) {
            problems.push(problem);
        }
    }
    problems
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
    pub(super) fn new(shares: &Shares, around: Around<'_>, warnings: Vec<String>) -> Self {
        let Around {
            dataset,
            servers,
            change,
            covers,
            missing,
            host,
        } = around;
        let wanted = |share: &&Share| {
            let holder = share.dataset.as_ref().map(|(name, _)| name.as_str());
            dataset.is_none() || holder == dataset
        };
        let managed = |share: &Share| change.is_ok() && share.origin == Origin::Managed;
        let form = |share: &Share, name: &str| match share.protocol {
            Protocol::Nfs => href("/shares/export?dataset=", name),
            Protocol::Smb => href("/shares/smb?dataset=", name) + &href("&share=", &share.name),
        };
        let foreign = |share: &Share| {
            let holder = share.dataset.as_ref();
            change.is_ok()
                && holder.is_some_and(|(name, _)| covers(name))
                && matches!(share.origin, Origin::External | Origin::OpenZfs)
                && share.state != share::State::Unsaved
                && share.whole
        };
        let mounted = |share: &Share| {
            let holder = share.dataset.as_ref().filter(|(_, mounted)| *mounted);
            holder.map(|(name, _)| form(share, name))
        };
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
            addresses: match (share.name.as_str(), share.state) {
                // Nobody can open these now, or each person has another one.
                ("homes", _) | (_, share::State::Inactive) => Vec::new(),
                (name, _) => addresses(share.protocol, host, name),
            },
            dataset: share
                .dataset
                .as_ref()
                .map(|(name, _)| (name.clone(), Tab::Sharing.href(name))),
            access: access(share),
            origin: origin(share),
            state: state(share),
            edit: managed(share).then(|| mounted(share)).flatten(),
            take: foreign(share).then(|| mounted(share)).flatten(),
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
            problems: match dataset {
                Some(_) => Vec::new(),
                None => problems(shares, missing),
            },
            changes: rows
                .iter()
                .any(|row| row.remove.is_some() || row.take.is_some()),
            smb: new(servers.smb, "SMB", "/shares/smb?dataset="),
            export: new(servers.nfs, "NFS", "/shares/export?dataset="),
            directory: dataset
                .filter(|_| change.is_ok())
                .map(|name| href("/shares/directory?dataset=", name)),
            existing: dataset
                .filter(|_| change.is_ok())
                .map(|name| href("/changes/permissions?dataset=", name)),
            denied: change.as_ref().err().cloned(),
            warnings,
            groups: match dataset {
                _ if rows.is_empty() => Vec::new(),
                Some(_) => vec![("", rows)],
                None => {
                    let (smb, nfs) = rows.into_iter().partition(|row| row.protocol == "SMB");
                    let groups: [(_, Vec<_>); 2] = [("SMB", smb), ("NFS", nfs)];
                    groups
                        .into_iter()
                        .filter(|(_, rows)| !rows.is_empty())
                        .collect()
                }
            },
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
    pub(super) link: Option<String>,
    pub(super) access: String,
    pub(super) limited: bool,
}

/// In the order in which the kernel asks.
pub(crate) fn permissions(found: &Permissions, accounts: &Accounts) -> Vec<PermissionRow> {
    let Accounts { users, groups } = accounts;
    let Owner { uid, gid, mode } = found.owner;
    let plain = Acl {
        group: bits(mode, 3),
        ..Acl::default()
    };
    let acl = found.acl.as_ref().unwrap_or(&plain);
    let row = |who, link, bits, masked| {
        let effective = if masked { acl.effective(bits) } else { bits };
        PermissionRow {
            who,
            link,
            access: access_name(effective),
            limited: effective != bits,
        }
    };
    let user = |id| {
        users
            .name(id)
            .filter(|name| users.person(name) == Some(id))
            .map(|name| href("/accounts#account:", name))
    };
    let group = |id, bits| {
        let link = groups
            .name(id)
            .filter(|name| accounts.shared_group(name))
            .map(|name| href("/accounts#group:", name));
        row(format!("Group {}", groups.label(id)), link, bits, true)
    };
    let mut rows = vec![row(
        format!("Owner {}", users.label(uid)),
        user(uid),
        bits(mode, 6),
        false,
    )];
    rows.extend(
        acl.users
            .iter()
            .map(|(&id, &bits)| row(users.label(id), user(id), bits, true)),
    );
    rows.push(group(gid, acl.group));
    rows.extend(acl.groups.iter().map(|(&id, &bits)| group(id, bits)));
    rows.push(row("Everyone else".into(), None, bits(mode, 0), false));
    rows
}

#[derive(Template)]
#[template(path = "shares.html")]
struct SharesPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    /// Whether the NFS server can be restarted and set up.
    restart: bool,
    nfsd_runs: bool,
    /// Whether a share can be added.
    add: bool,
    shares: Table,
}

pub(crate) fn shares(
    found: &Discovery,
    frame: Frame<'_>,
    shares: &Shares,
    access: &Result<(), String>,
    covers: &dyn Fn(&str) -> bool,
    missing: &[Missing],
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
        restart: shares.nfsd_runs && access.is_ok(),
        nfsd_runs: shares.nfsd_runs,
        add: access.is_ok() && !places(found, covers).is_empty(),
        shares: Table::new(
            shares,
            Around {
                dataset: None,
                servers: found.servers,
                change: access,
                covers,
                missing: found.datasets.is_ok().then_some(missing),
                host: frame.site.host,
            },
            Vec::new(),
        ),
        frame,
    };
    page(StatusCode::OK, &page_data)
}

/// The mounted filesystems that the helper may share.
fn places(found: &Discovery, covers: &dyn Fn(&str) -> bool) -> Vec<String> {
    let all = found.datasets.iter().flatten();
    let mounted = all.filter(|(name, dataset)| dataset.mounted_at().is_some() && covers(name));
    mounted.map(|(name, _)| name.clone()).collect()
}

#[derive(Template)]
#[template(path = "share-add.html")]
struct AddPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    datasets: Vec<String>,
    servers: Servers,
}

/// Which dataset to share, and how. The form of the share follows.
pub(crate) fn add(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    covers: &dyn Fn(&str) -> bool,
) -> Response {
    let page_data = AddPage {
        nav: nav(found, None, false),
        step: Some(Step::Configure),
        datasets: places(found, covers),
        servers: found.servers,
        frame,
    };
    page(status, &page_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(state: share::State, guarded: bool, dataset: Option<bool>) -> Share {
        Share {
            protocol: Protocol::Nfs,
            name: "/srv".into(),
            path: "/srv".into(),
            access: Vec::new(),
            origin: Origin::Managed,
            file: None,
            state,
            guarded,
            whole: dataset.is_some(),
            dataset: dataset.map(|mounted| ("tank".into(), mounted)),
        }
    }

    #[test]
    fn a_share_without_its_filesystem_never_looks_active() {
        let shown = |saved, guarded, mounted| state(&share(saved, guarded, Some(mounted))).text;
        use share::State::{Active, Inactive};
        assert_eq!(shown(Active, true, true), "Active");
        assert_eq!(shown(Active, true, false), "Not mounted");
        assert_eq!(
            shown(Active, false, false),
            "Not mounted, directory exposed"
        );
        assert_eq!(shown(Inactive, false, false), "Not active");
    }

    #[test]
    fn a_problem_says_whether_a_share_is_open_closed_or_lost() {
        use share::State::{Active, Inactive};
        let found_with = |list: Vec<Share>, missing: Option<&[Missing]>| {
            let shares = Shares {
                shares: list,
                ..Shares::default()
            };
            let texts = problems(&shares, missing).into_iter();
            texts
                .map(|p| format!("{}: {}", p.title, p.text))
                .collect::<Vec<_>>()
        };
        let found = |list, known: bool| found_with(list, known.then_some(&[]));
        let one = |share: Share| found(vec![share], true).join("\n");
        assert!(one(share(Active, false, Some(false))).contains("fill the directory"));
        assert!(one(share(Active, true, Some(false))).contains("until it is mounted"));
        let lost = one(share(Active, true, None));
        assert!(
            lost.starts_with("The NFS export /srv has lost its dataset"),
            "{lost}"
        );
        // The pool may only be missing since a restart.
        assert!(lost.contains("import it"), "{lost}");
        assert!(!lost.contains("now. Remove the share"), "{lost}");
        for fine in [share(Active, true, Some(true)), share(Inactive, true, None)] {
            assert_eq!(one(fine), "");
        }
        let gone = |name: &str| Missing {
            guid: 1,
            name: name.into(),
            at: 1,
            away: false,
            replaced: false,
        };
        let with = |missing: &[Missing]| {
            found_with(vec![share(Active, true, None)], Some(missing)).join("")
        };
        assert!(with(&[gone("tank")]).contains("belongs to tank, import that pool"));
        assert!(with(&[gone("tank"), gone("usb")]).contains("import that: tank, usb."));
        // Without the datasets nobody can tell, and one line is enough for two servers.
        assert!(found(vec![share(Active, true, None)], false).is_empty());
        let twice = || share(Active, true, Some(false));
        assert_eq!(found(vec![twice(), twice()], true).len(), 1);
    }
}
