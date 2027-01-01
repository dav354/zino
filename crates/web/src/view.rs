//! Server-rendered pages. The URL holds the selection.

use std::fmt::{self, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use askama::Template;
use askama::filters::{self, Safe, escape};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};

use crate::messages::{describe, explain};
use dashboard::Check;
use icon::Icon;
use nav::{Branch, nav};
use zino_core::config::Settings;
use zino_core::discovery::{Discovery, Kept};
use zino_core::format::rfc3339;
use zino_core::maintenance::{Observed, Op};
use zino_core::zpool::ReadError;

pub(crate) use dashboard::dashboard;
pub(crate) use history::history;
pub(crate) use outcome::{Edit, Outcome, Step, difference, outcome};
pub(crate) use panel::Panel;

pub(crate) mod accounts;
pub(crate) mod attention;
pub(crate) mod calendar;
pub(crate) mod create;
mod dashboard;
pub(crate) mod dataset;
pub(crate) mod disk;
pub(crate) mod field;
mod history;
pub(crate) mod host;
mod icon;
pub(crate) mod mountpoint;
mod nav;
pub(crate) mod nfsd;
mod outcome;
pub(crate) mod panel;
pub(crate) mod pool;
pub(crate) mod property;
mod redundancy;
pub(crate) mod schedules;
pub(crate) mod selftests;
pub(crate) mod setting;
pub(crate) mod settings;
pub(crate) mod share_forms;
pub(crate) mod shares;
pub(crate) mod snapshot;
pub(crate) mod snapshots;

/// Which part of a page a request asked for. Never what it is allowed to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// The full document; the only shape without scripts.
    Page,
    /// Tree and main part, below the header and above the task panel.
    Workspace,
    /// The main part alone, inside the open dialog.
    Dialog,
    /// One value of a table, with or without its field.
    Cell,
}

/// A time as markup. Without scripts it reads as UTC; units.js makes it short and local.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Moment(String);

impl From<SystemTime> for Moment {
    fn from(at: SystemTime) -> Self {
        Self(rfc3339(at))
    }
}

/// Seconds since the epoch.
impl From<u64> for Moment {
    fn from(secs: u64) -> Self {
        (UNIX_EPOCH + Duration::from_secs(secs)).into()
    }
}

impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(exact) = self;
        let plain = exact.replace('T', " ").replace('Z', " UTC");
        write!(
            f,
            r#"<time datetime="{exact}" title="{plain}">{plain}</time>"#
        )
    }
}

/// A message for the page: what stands in backticks as code, each line on its own.
pub(crate) fn coded(text: impl AsRef<str>) -> Safe<String> {
    let mut markup = String::new();
    for (i, part) in text.as_ref().split('`').enumerate() {
        let Ok(part) = escape(part, filters::Html);
        let part = part.to_string();
        match i % 2 {
            0 => markup += &part.replace('\n', "<br />"),
            _ => markup += &format!("<code>{part}</code>"),
        }
    }
    Safe(markup)
}

/// How a page looks, as attributes of its root.
#[derive(Clone, Copy)]
pub(crate) struct Look {
    pub(crate) theme: &'static str,
    pub(crate) text_size: &'static str,
}

impl From<&Settings> for Look {
    fn from(settings: &Settings) -> Self {
        Self {
            theme: settings.theme.0,
            text_size: settings.text_size.0,
        }
    }
}

/// Who is looking at which host, and which part of the page they need.
#[derive(Clone, Copy)]
pub(crate) struct Site<'a> {
    pub(crate) host: &'a str,
    pub(crate) user: &'a str,
    /// May only look.
    pub(crate) viewer: bool,
    pub(crate) shape: Shape,
    pub(crate) look: Look,
    /// Changes that nobody applied yet.
    pub(crate) drafts: [Draft; 3],
}

/// Waiting changes of one kind, or none.
#[derive(Clone, Copy)]
pub(crate) struct Draft {
    pub(crate) count: usize,
    pub(crate) id: &'static str,
    pub(crate) what: &'static str,
    /// The page they belong to.
    pub(crate) place: &'static str,
}

pub(crate) fn page(status: StatusCode, template: &impl Template) -> Response {
    match template.render() {
        Ok(html) => (status, Html(html)).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Shown instead of a result when the session ended: a page, or the content of the dialog.
#[derive(Template)]
#[template(path = "expired.html")]
struct Expired {
    full: bool,
    look: Look,
}

/// The request had no valid session, so nothing was planned or applied.
pub(crate) fn expired(shape: Shape, look: Look) -> Response {
    let full = shape != Shape::Dialog;
    let mut response = page(StatusCode::UNAUTHORIZED, &Expired { full, look });
    if matches!(shape, Shape::Workspace | Shape::Cell) {
        // HTMX then leaves the page instead of swapping this answer in.
        let login = HeaderValue::from_static("/login");
        response.headers_mut().insert("hx-redirect", login);
    }
    response
}

/// Header, breadcrumb and refresh line.
pub(crate) struct Frame<'a> {
    site: Site<'a>,
    crumbs: Vec<Crumb>,
    disks: Vec<(String, String)>,
    observed: Moment,
    path: String,
    title: String,
    pub(crate) panel: Panel,
    /// Whether the host has a server for file shares.
    shares: bool,
}

struct Crumb {
    label: String,
    href: String,
}

pub(crate) fn unreadable(what: &str, error: ReadError) -> String {
    format!(
        "Could not read {what}: {}. {}",
        describe(error),
        explain(error)
    )
}

/// Current data, or the retained copy alongside the error that replaced it.
struct Reading<'d, T> {
    data: Option<&'d T>,
    error: Option<ReadError>,
    since: Option<String>,
}

fn reading<'d, T>(current: &'d Result<T, ReadError>, kept: &'d Option<Kept<T>>) -> Reading<'d, T> {
    match current {
        Ok(data) => Reading {
            data: Some(data),
            error: None,
            since: None,
        },
        Err(error) => Reading {
            data: kept.as_ref().map(|k| &k.data),
            error: Some(*error),
            since: kept.as_ref().map(|k| rfc3339(k.observed_at)),
        },
    }
}

impl<T> Reading<'_, T> {
    /// A sentence for a failed section, or `None` when it is current.
    fn note(&self, what: &str) -> Option<String> {
        let error = self.error?;
        let problem = unreadable(what, error);
        Some(match &self.since {
            Some(since) => {
                format!("{problem} Showing the last successful reading from {since}.")
            }
            None => problem,
        })
    }

    fn check(&self, label: &'static str, ok: String) -> Check {
        let (state, text) = match (self.error, &self.since) {
            (None, _) => ("ok", ok),
            (Some(e), Some(since)) => ("stale", format!("{} Last read {since}.", explain(e))),
            (Some(e), None) => ("error", explain(e).into()),
        };
        Check { label, state, text }
    }
}

/// Percent-encode a dataset name for a path, keeping `/` as a separator.
pub(crate) fn href(prefix: &str, name: &str) -> String {
    let mut out = String::from(prefix);
    for byte in name.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b':' | b'/' => {
                out.push(byte as char)
            }
            _ => _ = write!(out, "%{byte:02X}"),
        }
    }
    out
}

fn aria(current: bool) -> &'static str {
    if current { "page" } else { "false" }
}

impl<'a> Frame<'a> {
    pub(crate) fn new(
        found: &Discovery,
        site: Site<'a>,
        path: String,
        title: String,
        panel: Panel,
    ) -> Self {
        Self {
            site,
            crumbs: Vec::new(),
            disks: nav::disk_links(found),
            observed: found.observed_at.into(),
            path,
            title,
            panel,
            shares: found.servers.any(),
        }
    }

    fn at_dashboard(&self) -> &'static str {
        aria(self.path == "/")
    }

    fn at_shares(&self) -> &'static str {
        aria(self.path == "/shares")
    }

    fn at_accounts(&self) -> &'static str {
        aria(self.path == "/accounts")
    }

    fn at_schedules(&self) -> &'static str {
        aria(self.path == "/schedules")
    }

    fn at_history(&self) -> &'static str {
        aria(self.path == "/history")
    }

    fn at_host(&self) -> &'static str {
        aria(self.path == "/host")
    }

    fn at_settings(&self) -> &'static str {
        aria(self.path == "/settings")
    }

    fn dashboard_icon(&self) -> Icon {
        icon::DASHBOARD
    }

    fn shares_icon(&self) -> Icon {
        icon::SHARES
    }

    fn accounts_icon(&self) -> Icon {
        icon::PEOPLE
    }

    fn schedules_icon(&self) -> Icon {
        icon::CLOCK
    }

    fn history_icon(&self) -> Icon {
        icon::LIST
    }

    fn host_icon(&self) -> Icon {
        icon::HOST
    }

    fn settings_icon(&self) -> Icon {
        icon::SLIDERS
    }

    fn page(&self) -> bool {
        self.site.shape == Shape::Page
    }

    fn dialog(&self) -> bool {
        matches!(self.site.shape, Shape::Dialog | Shape::Cell)
    }
}

#[derive(Template)]
#[template(path = "notice.html")]
struct Notice<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    heading: String,
    message: String,
}

fn notice(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    heading: String,
    message: String,
) -> Response {
    let nav = nav(found, None, false);
    page(
        status,
        &Notice {
            frame,
            nav,
            heading,
            message,
        },
    )
}

/// A vanished target gets an explanation, never a substitute.
fn missing(found: &Discovery, frame: Frame<'_>, kind: &str, name: &str) -> Response {
    let message = format!(
        "{kind} {name} is not in the current reading. It may have been destroyed, renamed or exported outside Zino. No other {} was selected in its place.",
        kind.to_lowercase()
    );
    notice(
        found,
        frame,
        StatusCode::NOT_FOUND,
        format!("{kind} not found"),
        message,
    )
}

/// One maintenance button: a form posting `op` to `action`.
pub(crate) struct Control {
    pub(crate) action: String,
    pub(crate) op: &'static str,
    pub(crate) label: &'static str,
}

impl Control {
    pub(crate) fn new(pool: &str, op: Op, observed: &Observed) -> Self {
        Self {
            action: format!("{}/maintenance", href("/pools/", pool)),
            op: op.name(),
            label: op.label(observed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_reads_as_utc_without_scripts() {
        assert_eq!(
            Moment::from(1_797_478_380).to_string(),
            r#"<time datetime="2026-12-17T03:33:00Z" title="2026-12-17 03:33:00 UTC">2026-12-17 03:33:00 UTC</time>"#
        );
    }

    #[test]
    fn names_are_percent_encoded_but_keep_their_hierarchy() {
        assert_eq!(
            href("/datasets/", "tank/my data:1.0"),
            "/datasets/tank/my%20data:1.0"
        );
        assert_eq!(href("/pools/", "a%b?c#d"), "/pools/a%25b%3Fc%23d");
    }
}
