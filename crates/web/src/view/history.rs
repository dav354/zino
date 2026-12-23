//! Native events and unit results from the journal.

use std::time::{Duration, UNIX_EPOCH};

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::nav::{Branch, nav};
use super::{Frame, page};
use crate::messages::describe;
use zino_core::discovery::Discovery;
use zino_core::format::rfc3339;
use zino_core::task::Entry;
use zino_core::zpool::ReadError;

struct HistoryRow {
    time: String,
    source: &'static str,
    subject: String,
    message: String,
}

#[derive(Template)]
#[template(path = "history.html")]
struct HistoryPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    rows: Vec<HistoryRow>,
    note: Option<String>,
}

/// Journal lines, newest first. Denied access is explained, not hidden.
pub(crate) fn history(
    found: &Discovery,
    frame: Frame<'_>,
    entries: &Result<Vec<Entry>, ReadError>,
) -> Response {
    let note = entries.as_ref().err().map(|&e| match e {
        ReadError::Denied => "The account running Zino cannot read the system journal. Add it to the systemd-journal group and restart Zino to see ZED events and scrub or TRIM unit messages. Live tasks do not need it.".into(),
        e => format!("Could not read the journal: {}.", describe(e)),
    });
    let rows = entries
        .as_ref()
        .map(|entries| {
            entries
                .iter()
                .rev()
                .map(|e| HistoryRow {
                    time: rfc3339(UNIX_EPOCH + Duration::from_micros(e.time)),
                    source: e.source,
                    subject: e
                        .unit
                        .clone()
                        .or_else(|| e.pool.clone())
                        .unwrap_or_default(),
                    message: e.message.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    let page_data = HistoryPage {
        nav: nav(found, None, false),
        rows,
        note,
        frame,
    };
    page(StatusCode::OK, &page_data)
}
