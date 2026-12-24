//! The forms for an export and for the owner of a top directory.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::{Choice, Problem, listed};
use super::nav::{Branch, nav};
use super::{Frame, Step, page};
use crate::workflow::shares::Accounts;
use zino_core::accounts::Names;
use zino_core::change::Owner;
use zino_core::discovery::Discovery;
use zino_core::share::{Access, Export};

/// A box to tick with its consequence.
struct Check {
    name: &'static str,
    label: &'static str,
    hint: String,
    on: bool,
}

pub(crate) struct ExportForm {
    dataset: String,
    path: String,
    write: String,
    read: String,
    checks: Vec<Check>,
    problem: Option<Problem>,
}

impl ExportForm {
    pub(crate) fn new(
        dataset: &str,
        export: &Export,
        below: &[&str],
        problem: Option<Problem>,
    ) -> Self {
        let clients = |write| {
            let clients = export.clients.iter().filter(|c: &&Access| c.write == write);
            let names: Vec<_> = clients.map(|client| client.who.as_str()).collect();
            names.join("\n")
        };
        let descendants = match below {
            [] => "Nothing is mounted below it now.".into(),
            below => format!("Without it, clients see {} as empty.", below.join(", ")),
        };
        Self {
            dataset: dataset.into(),
            path: export.path.clone(),
            write: clients(true),
            read: clients(false),
            checks: vec![
                Check {
                    name: "descendants",
                    label: "Include filesystems below",
                    hint: descendants,
                    on: export.descendants,
                },
                Check {
                    name: "trust_root",
                    label: "Trust root on clients",
                    hint: "Root on a client can then read and change every file.".into(),
                    on: export.trust_root,
                },
                Check {
                    name: "asynchronous",
                    label: "Confirm writes early",
                    hint: "Faster, but a crash of this host can lose confirmed data.".into(),
                    on: export.asynchronous,
                },
            ],
            problem,
        }
    }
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
    owner: Vec<Choice>,
    group: Vec<Choice>,
    rights: [(&'static str, &'static str, Vec<Choice>); 2],
    keep_group: bool,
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

fn right(bits: u32) -> Vec<Choice> {
    let chosen = match bits & 7 {
        bits if bits & 2 != 0 => "write",
        bits if bits & 4 != 0 => "read",
        _ => "none",
    };
    let options = [
        ("write", "read and write"),
        ("read", "read"),
        ("none", "no access"),
    ];
    let options = options.map(|(value, label)| (value.to_owned(), label.to_owned()));
    listed(chosen, options.into())
}

impl DirectoryForm {
    pub(crate) fn new(
        dataset: &str,
        path: String,
        now: Owner,
        wanted: Owner,
        accounts: &Accounts,
        problem: Option<Problem>,
    ) -> Self {
        Self {
            dataset: dataset.into(),
            path,
            now: accounts.describe(now),
            owner: people(&accounts.users, wanted.uid),
            group: people(&accounts.groups, wanted.gid),
            rights: [
                ("group_right", "Group may", right(wanted.mode >> 3)),
                ("others_right", "Others may", right(wanted.mode)),
            ],
            keep_group: wanted.mode & 0o2000 != 0,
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
