//! The settings page: how Zino looks for this person, the session and what the host offers.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::dashboard::{Check, checks};
use super::field::Choice;
use super::nav::{Branch, nav};
use super::{Frame, page};
use crate::messages::reason;
use crate::session::{Member, Source};
use crate::workflow::settings::Known;
use zino_core::config::{HOST_FILE, Origin, Problem, TEXT_SIZES, THEMES};
use zino_core::discovery::Discovery;
use zino_core::reason::Reason;

#[derive(Template)]
#[template(path = "settings.html")]
struct Settings<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    checks: Vec<Check>,
    rows: [Row; 2],
    /// The full name of somebody without a Linux account.
    identity: Option<&'a str>,
    /// The version of the file that these values come from.
    seen: String,
    /// Whether one of them can change now.
    writes: bool,
    problem: Option<(Reason, &'static str)>,
    /// What does not count, and in which file.
    notes: Vec<String>,
}

struct Row {
    key: &'static str,
    label: &'static str,
    value: &'static str,
    source: String,
    /// Whether the person chose it.
    own: bool,
    plain: Vec<Choice>,
    /// Those that stand under a heading of their own.
    palettes: Vec<Choice>,
}

/// Which file sets it.
fn file(origin: Origin, place: &str) -> String {
    match origin {
        Origin::Person => place.into(),
        Origin::Host => HOST_FILE.into(),
        Origin::BuiltIn => "default".into(),
    }
}

fn note(file: &str, problem: &Problem) -> String {
    let line = problem.line.map(|line| format!(", line {line}"));
    format!("`{file}`{}: {}", line.unwrap_or_default(), problem.text)
}

type Names = &'static [(&'static str, &'static str)];

fn row(
    key: &'static str,
    label: &'static str,
    (value, origin): (&'static str, Origin),
    names: [Names; 2],
    place: &str,
) -> Row {
    let choices = |names: Names| {
        let choice = |(name, label): &(&str, &str)| Choice {
            value: (*name).into(),
            label: (*label).into(),
            selected: *name == value,
        };
        names.iter().map(choice).collect()
    };
    let [plain, palettes] = names.map(choices);
    Row {
        key,
        label,
        value,
        source: file(origin, place),
        own: origin == Origin::Person,
        plain,
        palettes,
    }
}

pub(crate) fn settings(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    known: &Known,
    (member, place): (&Member, &str),
    writes: bool,
    problem: Option<(Reason, &'static str)>,
) -> Response {
    let settings = &known.settings;
    let (themes, palettes) = THEMES.split_at(3);
    let mut notes: Vec<_> = known.host.iter().map(|p| note(HOST_FILE, p)).collect();
    match &known.person {
        Ok(own) => notes.extend(own.file.problems.iter().map(|p| note(place, p))),
        // The refusal already says it.
        Err(_) if problem.is_some() => {}
        Err(refused) => notes.push(reason(*refused, member.settings()).into()),
    }
    let page_data = Settings {
        nav: nav(found, None, false),
        checks: checks(found),
        rows: [
            row("theme", "Theme", settings.theme, [themes, palettes], place),
            row(
                "text_size",
                "Text size",
                settings.text_size,
                [&TEXT_SIZES, &[]],
                place,
            ),
        ],
        identity: match member.source {
            Source::Account => None,
            Source::Provider { .. } => Some(&member.name),
        },
        seen: match &known.person {
            Ok(own) => own.version.clone().unwrap_or_default(),
            Err(_) => String::new(),
        },
        writes: writes && known.person.is_ok(),
        problem,
        notes,
        frame,
    };
    page(status, &page_data)
}
