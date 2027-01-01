//! The accounts and groups of the host, and who can sign in over SMB.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::{Choice, Problem, listed};
use super::nav::{Branch, State, nav};
use super::{Frame, Step, page};
use crate::messages::{Kind, Start, problem, reason};
use crate::workflow::Access;
use crate::workflow::accounts::Accounts;
use zino_core::accounts::{PeopleAction, can_become_root};
use zino_core::discovery::Discovery;
use zino_core::reason::Reason;
use zino_core::share::SmbAccounts;

#[derive(Template)]
#[template(path = "accounts.html")]
struct AccountsPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    people: Vec<Person>,
    groups: Vec<Group>,
    /// Whether the helper may create accounts and groups and change members.
    changes: bool,
    smb: bool,
    smb_changes: bool,
    notes: Vec<String>,
}

struct Person {
    name: String,
    uid: u32,
    groups: Vec<String>,
    smb: Option<Smb>,
}

/// Whether someone can sign in over SMB.
struct Smb {
    state: State,
    /// Whether it may get a password.
    password: bool,
    /// Changes besides the password, by their name in the form.
    more: Vec<(&'static str, &'static str)>,
}

struct Group {
    name: String,
    gid: u32,
    members: Vec<String>,
    add_href: String,
    /// Those who can leave it.
    listed: Vec<String>,
}

/// `closed` accounts only lose access (see [`Reason::PasswordSync`]).
fn smb(entry: Option<bool>, closed: bool) -> Smb {
    let (text, class, mut more) = match entry {
        Some(true) => (
            "Active",
            "ok",
            vec![("disable", "Disable"), ("remove", "Remove")],
        ),
        Some(false) => (
            "Disabled",
            "off",
            vec![("enable", "Enable"), ("remove", "Remove")],
        ),
        None => ("No password", "off", Vec::new()),
    };
    more.retain(|(action, _)| !closed || *action != "enable");
    let text = text.into();
    Smb {
        state: State { text, class },
        password: !closed,
        more,
    }
}

/// `known` and `may_change` say why they are missing. `known` is `None` without Samba.
pub(crate) fn accounts(
    found: &Discovery,
    frame: Frame<'_>,
    accounts: &Accounts,
    known: Option<Result<SmbAccounts, String>>,
    synced: bool,
    may_change: Result<(), String>,
    start: Start,
) -> Response {
    let (users, groups) = (&accounts.users, &accounts.groups);
    let people = accounts.people();
    let shared = accounts.shared_groups();
    let mut notes = Vec::new();
    let smb_known = known.and_then(|known| known.map_err(|note| notes.push(note)).ok());
    if smb_known
        .as_ref()
        .is_some_and(|known| !known.changes && !frame.site.viewer)
    {
        let missing = Access::Refused(Reason::SmbUsersNotGranted);
        notes.push(problem::access(&missing, Kind::Accounts, "", start));
    }
    let smb_changes = !frame.site.viewer && smb_known.as_ref().is_some_and(|known| known.changes);
    let closed = |name: &str| synced && can_become_root(users, groups, name);
    let mut without = people.clone();
    without.retain(|name| closed(name));
    if smb_changes && !without.is_empty() {
        let why = reason(Reason::PasswordSync, Kind::Accounts).trim_end_matches(" Nothing ran.");
        notes.push(format!(
            "Zino neither sets nor enables the SMB password of {}. {why}",
            without.join(", ")
        ));
    }
    let changes = may_change.map_err(|note| notes.push(note)).is_ok();
    // Without a helper the reason is the same for both.
    notes.dedup();
    let person = |name: &&str| {
        let of = shared.iter().filter(|group| groups.has(group, users, name));
        Some(Person {
            name: (*name).into(),
            uid: users.person(name)?,
            groups: of.map(|group| (*group).to_owned()).collect(),
            smb: smb_known
                .as_ref()
                .map(|known| smb(known.entries.get(*name).copied(), closed(name))),
        })
    };
    let group = |name: &&str| {
        let mut members = people.clone();
        members.retain(|person| groups.has(name, users, person));
        let listed = groups.members(name).into_iter();
        Some(Group {
            name: (*name).into(),
            gid: groups.person(name)?,
            members: members.into_iter().map(str::to_owned).collect(),
            add_href: super::href("/accounts/change?action=join&group=", name),
            listed: listed
                .filter(|member| users.person(member).is_some())
                .map(str::to_owned)
                .collect(),
        })
    };
    let page_data = AccountsPage {
        nav: nav(found, None, false),
        people: people.iter().filter_map(person).collect(),
        groups: shared.iter().filter_map(group).collect(),
        changes,
        smb: smb_known.is_some(),
        smb_changes,
        notes,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

/// The form for one change.
#[derive(Template)]
#[template(path = "person.html")]
struct PersonPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    heading: String,
    action: &'static str,
    name: &'a str,
    /// The group and who can still join it.
    group: Option<(&'a str, Vec<Choice>)>,
    hint: &'static str,
    problem: Option<Problem>,
}

pub(crate) fn heading(action: PeopleAction, group: Option<&str>) -> String {
    let group = group.unwrap_or_default();
    match action {
        PeopleAction::CreateAccount => "Create account".into(),
        PeopleAction::CreateGroup => "Create group".into(),
        PeopleAction::Join => format!("Add a member to {group}"),
        PeopleAction::Leave => format!("Remove a member from {group}"),
    }
}

pub(crate) fn person(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    accounts: &Accounts,
    (action, name, group): (PeopleAction, &str, Option<&str>),
    problem: Option<Problem>,
) -> Response {
    let choices = |group| {
        let mut others = accounts.people();
        others.retain(|name| !accounts.groups.has(group, &accounts.users, name));
        let options = others.into_iter().map(|name| (name.into(), name.into()));
        listed(name, options.collect())
    };
    let page_data = PersonPage {
        nav: nav(found, None, false),
        step: Some(Step::Configure),
        heading: heading(action, group),
        action: action.name(),
        name,
        group: group.map(|group| (group, choices(group))),
        hint: match action {
            PeopleAction::CreateAccount => {
                "It gets a group of the same name, and no login or password for this host."
            }
            _ => "",
        },
        problem,
        frame,
    };
    page(status, &page_data)
}
