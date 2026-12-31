//! Taking a snapshot, and what can be done with one.

use std::time::SystemTime;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::dataset::{Changes, SnapshotRow, Tab};
use super::field::Problem;
use super::nav::{Branch, nav};
use super::{Frame, Step, page};
use zino_core::discovery::Discovery;
use zino_system::clock;

/// The page of one snapshot by its full name.
pub(crate) fn href(snapshot: &str) -> String {
    super::href("/snapshots/", snapshot)
}

/// Where a snapshot of `dataset` starts.
pub(crate) fn take_href(dataset: &str) -> String {
    super::href("/changes/snapshot?dataset=", dataset)
}

#[derive(Template)]
#[template(path = "take.html")]
struct TakePage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    back_href: String,
    dataset: &'a str,
    name: &'a str,
    recursive: bool,
    /// Whether descendants exist that a recursive snapshot would include.
    children: bool,
    problem: Option<Problem>,
}

pub(crate) fn take(
    found: &Discovery,
    mut frame: Frame<'_>,
    status: StatusCode,
    (dataset, name, recursive): (&str, &str, bool),
    problem: Option<Problem>,
) -> Response {
    frame.path = take_href(dataset);
    let below = format!("{dataset}/");
    let page_data = TakePage {
        nav: nav(found, Some(dataset), false),
        step: Some(Step::Configure),
        back_href: super::href("/datasets/", dataset),
        children: recursive
            || found
                .datasets
                .as_ref()
                .is_ok_and(|all| all.keys().any(|name| name.starts_with(&below))),
        dataset,
        name,
        recursive,
        problem,
        frame,
    };
    page(status, &page_data)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The day of a snapshot for a file name, with the year unless it is the current one.
pub(crate) fn day(taken: SystemTime, now: SystemTime) -> String {
    let Some(at) = clock::local(taken) else {
        return String::new();
    };
    let day = format!("{} {}", at.day, MONTHS[usize::from(at.month) - 1]);
    match clock::local(now) {
        Some(now) if now.year == at.year => day,
        _ => format!("{day} {}", at.year),
    }
}

/// The name for a restored file: `taxes (18 Dec).ods`. workspace.js proposes the same.
pub(crate) fn restored_name(path: &str, date: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (stem, end) = match name.rfind('.') {
        // A leading dot starts no extension.
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    };
    match date {
        "" => format!("{stem} (restored){end}"),
        date => format!("{stem} ({date}){end}"),
    }
}

/// What the form for a file restore starts with.
pub(crate) struct RestoreFields {
    pub(crate) snapshot: String,
    pub(crate) path: String,
    pub(crate) name: String,
    /// The day of the snapshot for the proposed name.
    pub(crate) date: String,
}

impl RestoreFields {
    fn example(&self) -> String {
        restored_name("taxes.ods", &self.date)
    }
}

#[derive(Template)]
#[template(path = "restore.html")]
struct RestorePage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    back_href: String,
    restore: RestoreFields,
    problem: Option<Problem>,
}

pub(crate) fn restore(
    found: &Discovery,
    mut frame: Frame<'_>,
    status: StatusCode,
    restore: RestoreFields,
    problem: Option<Problem>,
) -> Response {
    frame.path = super::href("/changes/restore?snapshot=", &restore.snapshot);
    let dataset = restore.snapshot.split('@').next();
    let page_data = RestorePage {
        nav: nav(found, dataset, false),
        step: Some(Step::Configure),
        back_href: href(&restore.snapshot),
        restore,
        problem,
        frame,
    };
    page(status, &page_data)
}

#[derive(Template)]
#[template(path = "snapshot.html")]
struct SnapshotPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    back_href: String,
    row: SnapshotRow,
    /// The other snapshots of the dataset, to compare with.
    others: Vec<String>,
    note: Option<String>,
    changes: Changes,
    restore: RestoreFields,
}

/// Show the snapshot `row`, to be compared with any of `others`.
pub(super) fn snapshot(
    found: &Discovery,
    mut frame: Frame<'_>,
    (row, taken): (SnapshotRow, SystemTime),
    others: Vec<SnapshotRow>,
    note: Option<String>,
    changes: Changes,
) -> Response {
    frame.path = href(&row.name);
    let page_data = SnapshotPage {
        nav: nav(found, Some(&changes.dataset), false),
        back_href: Tab::Snapshots.href(&changes.dataset),
        restore: RestoreFields {
            snapshot: row.name.clone(),
            path: String::new(),
            name: String::new(),
            date: day(taken, found.observed_at),
        },
        row,
        others: others.into_iter().map(|row| row.name).collect(),
        note,
        changes,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_restored_file_keeps_its_extension() {
        for (path, name) in [
            ("a/taxes.ods", "taxes (18 Dec).ods"),
            ("notes", "notes (18 Dec)"),
            (".profile", ".profile (18 Dec)"),
            ("a.b/c", "c (18 Dec)"),
        ] {
            assert_eq!(restored_name(path, "18 Dec"), name);
        }
        assert_eq!(restored_name("a.txt", ""), "a (restored).txt");
    }

    #[test]
    fn another_year_is_part_of_the_day() {
        // Around noon, so no time zone changes the year.
        let at = |days: u64| SystemTime::UNIX_EPOCH + Duration::from_secs((12 + 24 * days) * 3600);
        assert!(day(at(20_804), at(20_812)).ends_with(" Dec"));
        assert!(day(at(20_804), at(20_904)).ends_with(" Dec 2026"));
    }
}
