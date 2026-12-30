//! A field for a time in the calendar syntax of systemd, and the dates that it means.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::Choice;
use super::page;
use zino_core::calendar::{Dates, MAX_LENGTH};

/// The next runs of a schedule, or why there are none.
pub(crate) struct Runs {
    pub(crate) problem: Option<String>,
    /// What runs, before its time; empty if the page is about one thing only.
    pub(crate) what: &'static str,
    /// The full form of the time.
    pub(super) normal: String,
    pub(super) dates: Vec<String>,
    /// What the operator has to know about them.
    pub(crate) notes: Vec<String>,
}

impl Runs {
    pub(crate) fn new(dates: &Dates) -> Self {
        let next = dates.next.iter().map(|date| date.shown.clone());
        Self {
            problem: None,
            what: "",
            normal: dates.normal.as_str().into(),
            dates: next.collect(),
            notes: Vec::new(),
        }
    }

    /// Something else than a time.
    pub(crate) fn note(note: &str) -> Self {
        Self {
            problem: None,
            what: "",
            normal: String::new(),
            dates: Vec::new(),
            notes: vec![note.into()],
        }
    }

    pub(crate) fn problem(problem: String) -> Self {
        Self {
            problem: Some(problem),
            what: "",
            normal: String::new(),
            dates: Vec::new(),
            notes: Vec::new(),
        }
    }
}

#[derive(Template)]
#[template(path = "runs.html")]
struct RunsPage {
    runs: Runs,
}

/// Only the runs, for the form that shows them while someone types.
pub(crate) fn runs(runs: Runs) -> Response {
    page(StatusCode::OK, &RunsPage { runs })
}

/// How a form names a field for a time and what belongs to it.
#[derive(Clone, Copy)]
pub(super) struct Labels {
    pub(super) name: &'static str,
    pub(super) field: &'static str,
    pub(super) preset: &'static str,
    pub(super) runs: &'static str,
}

/// The only field for a time in its form.
pub(super) const WHEN: Labels = Labels {
    name: "when",
    field: "When",
    preset: "Preset",
    runs: "Next runs",
};

/// A text field, and a list that fills it.
pub(crate) struct TimeField {
    pub(super) labels: Labels,
    pub(super) value: String,
    pub(super) presets: Vec<Choice>,
    /// Where the form asks for the runs of what is typed.
    pub(super) runs_at: &'static str,
    pub(super) runs: Option<Runs>,
    /// The longest text that it takes.
    pub(super) longest: usize,
}

impl TimeField {
    /// `presets` are texts with their labels.
    pub(super) fn new(
        labels: Labels,
        value: &str,
        presets: Vec<(&'static str, String)>,
        runs_at: &'static str,
        runs: Option<Runs>,
    ) -> Self {
        let custom = std::iter::once(("", "Custom".to_owned()));
        let known = presets.iter().any(|(text, _)| *text == value);
        let choice = |(text, label): (&str, String)| Choice {
            selected: text == if known { value } else { "" },
            value: text.into(),
            label,
        };
        Self {
            labels,
            value: value.into(),
            presets: custom.chain(presets).map(choice).collect(),
            runs_at,
            runs,
            longest: MAX_LENGTH,
        }
    }
}
