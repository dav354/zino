//! The page with every task and event.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::nav::{Branch, nav};
use super::panel::{Journal, Panel};
use super::{Frame, page};
use zino_core::discovery::Discovery;

#[derive(Template)]
#[template(path = "history.html")]
struct HistoryPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    list: Panel,
}

/// The list of the panel with all events of the journal.
pub(crate) fn history(
    found: &Discovery,
    frame: Frame<'_>,
    list: Panel,
    journal: &Journal,
) -> Response {
    let mut list = list.with(journal, usize::MAX);
    list.id = "history-list";
    let page_data = HistoryPage {
        nav: nav(found, None, false),
        list,
        frame,
    };
    page(StatusCode::OK, &page_data)
}
