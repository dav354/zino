//! The NFS server: its settings and its clients.

use askama::Template;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use super::field::Problem;
use super::host::Row;
use super::nav::{Branch, nav};
use super::setting::{Control, Field, Place, Value};
use super::{Frame, page};
use crate::workflow::nfsd::{Changes, Host, Setting};
use zino_core::discovery::Discovery;
use zino_core::share::{MAX_THREADS, NfsServer};

/// The element of the Shares page that the answer replaces.
pub(crate) const PART: &str = "nfs-server";
const PLACE: Place = Place {
    home: "/shares/nfs",
    change: "/shares/nfs/change",
    remove: "/shares/nfs/remove",
};

#[derive(Template)]
#[template(path = "nfs-server.html")]
struct ServerPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    server: Result<NfsServer, String>,
    rows: Vec<Row>,
    /// Whether they can change.
    change: bool,
}

fn meaning(setting: Setting) -> String {
    match setting {
        Setting::Threads(_) => "Requests served at the same time".into(),
        Setting::Version(version, _) => format!("NFS {}", version.number()),
    }
}

fn text(setting: Setting) -> String {
    match setting {
        Setting::Threads(threads) => threads.to_string(),
        Setting::Version(_, on) => if on { "on" } else { "off" }.into(),
    }
}

/// How the server runs with one setting and what the draft makes of it.
pub(crate) fn value(host: &Host, key: &str, draft: &Changes) -> Value {
    let running = Setting::all(&host.server.settings);
    let running = running.into_iter().find(|setting| setting.key() == key);
    let shown = running.map(text).unwrap_or_default();
    Value {
        drafted: draft.get(key).copied().map(text),
        change: true,
        ..Value::new(PLACE, key, key, shown)
    }
}

fn row(host: &Host, running: Setting, next: Setting, draft: &Changes, change: bool) -> Row {
    let key = running.key();
    let configured = host.configured();
    let file = configured.file(key);
    let mut value = value(host, key, draft);
    value.change = change;
    Row {
        name: key.into(),
        value,
        saved: file.map(|_| text(next)).unwrap_or_default(),
        pending: next != running,
        meaning: meaning(running),
        source: file.unwrap_or_default().into(),
        ..Row::default()
    }
}

/// `part` leaves the link in place if there is nothing to show.
pub(crate) fn server(
    found: &Discovery,
    frame: Frame<'_>,
    host: Result<Host, String>,
    draft: &Changes,
    change: bool,
    part: bool,
) -> Response {
    if part && host.is_err() {
        return StatusCode::NO_CONTENT.into_response();
    }
    let rows = host.iter().flat_map(|host| {
        let running = Setting::all(&host.server.settings);
        let both = running.into_iter().zip(Setting::all(&host.next()));
        both.map(|(running, next)| row(host, running, next, draft, change))
    });
    let page_data = ServerPage {
        nav: nav(found, None, false),
        rows: rows.collect(),
        change,
        server: host.map(|host| host.server),
        frame,
    };
    page(StatusCode::OK, &page_data)
}

/// The field for one setting, with what its page says about it. `text` is what someone entered.
pub(crate) fn field(
    host: &Host,
    setting: Setting,
    entered: Option<String>,
    problem: Option<Problem>,
) -> (Field, [String; 2]) {
    let (control, hint) = match setting {
        Setting::Threads(_) => (Control::Number, format!("From 1 to {MAX_THREADS}.")),
        Setting::Version(_, on) => (
            Control::Check(on),
            "At least one version stays on.".to_owned(),
        ),
    };
    let key = setting.key();
    let running = Setting::all(&host.server.settings).into_iter();
    let mut running = running.filter(|running| running.key() == key).map(text);
    let mut state = format!("Running: {}.", running.next().unwrap_or_default());
    if let (Some(file), Some(next)) = (host.configured().file(key), host.setting(key)) {
        state += &format!(" Saved: {} in {file}.", text(next));
    }
    let field = Field {
        control,
        value: entered.unwrap_or_else(|| text(setting)),
        hint: format!("{hint} A change restarts the NFS server."),
        reset: false,
        problem,
    };
    (field, [format!("{}.", meaning(setting)), state])
}
