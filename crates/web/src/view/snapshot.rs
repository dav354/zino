//! Taking a snapshot, and what can be done with one.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::dataset::{Changes, SnapshotRow, Tab};
use super::field::Problem;
use super::nav::{Branch, nav};
use super::{Frame, Step, page};
use zino_core::discovery::Discovery;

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
}

/// Show the snapshot `row`, to be compared with any of `others`.
pub(super) fn snapshot(
    found: &Discovery,
    mut frame: Frame<'_>,
    row: SnapshotRow,
    others: Vec<SnapshotRow>,
    note: Option<String>,
    changes: Changes,
) -> Response {
    frame.path = href(&row.name);
    let page_data = SnapshotPage {
        nav: nav(found, Some(&changes.dataset), false),
        back_href: Tab::Snapshots.href(&changes.dataset),
        row,
        others: others.into_iter().map(|row| row.name).collect(),
        note,
        changes,
        frame,
    };
    page(StatusCode::OK, &page_data)
}
