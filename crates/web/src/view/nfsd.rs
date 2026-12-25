//! The NFS server: how it runs, its clients and the form for its settings.

use askama::Template;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use super::field::Problem;
use super::nav::{Branch, nav};
use super::{Frame, Step, page};
use zino_core::discovery::Discovery;
use zino_core::share::{Configured, MAX_THREADS, NfsServer, NfsSettings, NfsVersion, OWN_NFS_CONF};

/// The element of the Shares page that the answer replaces.
pub(crate) const PART: &str = "nfs-server";

#[derive(Template)]
#[template(path = "nfs-server.html")]
struct ServerPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    server: Result<NfsServer, String>,
}

impl ServerPage<'_> {
    fn versions(&self, server: &NfsServer) -> String {
        let numbers: Vec<_> = server
            .settings
            .versions
            .iter()
            .map(|v| v.number())
            .collect();
        numbers.join(", ")
    }
}

/// `part` leaves the link in place if there is nothing to show.
pub(crate) fn server(
    found: &Discovery,
    frame: Frame<'_>,
    server: Result<NfsServer, String>,
    part: bool,
) -> Response {
    if part && server.is_err() {
        return StatusCode::NO_CONTENT.into_response();
    }
    let page_data = ServerPage {
        nav: nav(found, None, false),
        server,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

struct VersionBox {
    name: &'static str,
    label: String,
    on: bool,
    hint: String,
}

pub(crate) struct SettingsForm {
    threads: u32,
    threads_hint: String,
    versions: Vec<VersionBox>,
    problem: Option<Problem>,
}

impl SettingsForm {
    pub(crate) fn new(
        settings: &NfsSettings,
        configured: &Configured,
        problem: Option<Problem>,
    ) -> Self {
        let origin = |key: &str| {
            let file = configured.file(key).filter(|file| *file != OWN_NFS_CONF);
            file.map(|file| format!("Set in {file}."))
                .unwrap_or_default()
        };
        let version = |version: NfsVersion| VersionBox {
            name: version.key(),
            label: format!("NFS {}", version.number()),
            on: settings.versions.contains(&version),
            hint: origin(version.key()),
        };
        Self {
            threads: settings.threads,
            threads_hint: origin("threads"),
            versions: NfsVersion::ALL.map(version).into(),
            problem,
        }
    }
}

#[derive(Template)]
#[template(path = "nfs-settings.html")]
struct SettingsPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    form: SettingsForm,
    most: u32,
}

pub(crate) fn settings(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    form: SettingsForm,
) -> Response {
    let page_data = SettingsPage {
        nav: nav(found, None, false),
        step: Some(Step::Configure),
        form,
        most: MAX_THREADS,
        frame,
    };
    page(status, &page_data)
}
