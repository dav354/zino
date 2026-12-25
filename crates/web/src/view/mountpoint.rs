//! The form that moves a filesystem to another path.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::{Field, Problem};
use super::nav::{Branch, nav};
use super::{Frame, Step, page};
use crate::messages;
use zino_core::change::inherited_path;
use zino_core::dataset::{DatasetKind, Source};
use zino_core::discovery::Discovery;

/// Where a change of the mountpoint of `dataset` starts.
pub(crate) fn href(dataset: &str) -> String {
    super::href("/changes/mountpoint?dataset=", dataset)
}

#[derive(Template)]
#[template(path = "mountpoint.html")]
struct MountpointPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    back_href: String,
    dataset: &'a str,
    now: String,
    field: Field,
    problem: Option<Problem>,
}

/// The control for a path of one's own; empty inherits.
pub(super) fn field(found: &Discovery, dataset: &str, path: &str) -> Field {
    let datasets = found.datasets.as_ref().ok();
    Field {
        value: path.into(),
        placeholder: datasets
            .and_then(|all| inherited_path(all, dataset))
            .unwrap_or_default(),
        hint: "Empty: inherit. Otherwise a new or empty directory where only root can write.",
        ..Field::new("mountpoint")
    }
}

/// Render the form. Without `path` it starts with the current one if that is its own.
pub(crate) fn mountpoint(
    found: &Discovery,
    mut frame: Frame<'_>,
    status: StatusCode,
    (dataset, path): (&str, Option<&str>),
    problem: Option<Problem>,
) -> Response {
    let known = found.datasets.as_ref().ok().and_then(|d| d.get(dataset));
    let current = known.and_then(|dataset| match &dataset.kind {
        DatasetKind::Filesystem { mountpoint, .. } => Some(mountpoint),
        DatasetKind::Volume { .. } => None,
    });
    let own = current.filter(|p| p.source == Source::Local);
    let path = path.unwrap_or_else(|| own.map_or("", |p| &p.value));
    frame.path = href(dataset);
    let page_data = MountpointPage {
        nav: nav(found, Some(dataset), false),
        step: Some(Step::Configure),
        back_href: super::href("/datasets/", dataset),
        dataset,
        now: current.map_or_else(
            || "unknown".into(),
            |p| format!("{} ({})", p.value, messages::source(&p.source)),
        ),
        field: field(found, dataset, path),
        problem,
        frame,
    };
    page(status, &page_data)
}
