//! The settings page: this tab's appearance, the session and what the host offers.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::dashboard::{Check, checks};
use super::nav::{Branch, nav};
use super::{Frame, page};
use zino_core::discovery::Discovery;

#[derive(Template)]
#[template(path = "settings.html")]
struct Settings<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    checks: Vec<Check>,
}

pub(crate) fn settings(found: &Discovery, frame: Frame<'_>) -> Response {
    let page_data = Settings {
        nav: nav(found, None, false),
        checks: checks(found),
        frame,
    };
    page(StatusCode::OK, &page_data)
}
