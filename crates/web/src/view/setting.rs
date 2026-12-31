//! One value of a table, and the field that it turns into in the same cell or on a page.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::{Choice, Problem};
use super::nav::{Branch, nav};
use super::{Frame, Shape, Step, href, page};
use zino_core::discovery::Discovery;

/// How the element of every value begins its ID, so that a request says that it came from one.
pub(crate) const ID: &str = "value-";

/// Where the values of one kind change.
#[derive(Clone, Copy, Default)]
pub(crate) struct Place {
    /// The page with the table.
    pub(crate) home: &'static str,
    pub(crate) change: &'static str,
    pub(crate) remove: &'static str,
}

pub(crate) enum Control {
    Text,
    Number,
    Choice(Vec<Choice>),
    Check(bool),
}

pub(crate) struct Field {
    pub(crate) control: Control,
    /// The text of a field to type in.
    pub(crate) value: String,
    /// What it takes: the range, the unit and what no value means.
    pub(crate) hint: String,
    /// Whether Zino has a line to take away.
    pub(crate) reset: bool,
    pub(crate) problem: Option<Problem>,
}

impl Field {
    pub(super) fn choices(&self) -> &[Choice] {
        match &self.control {
            Control::Choice(choices) => choices,
            _ => &[],
        }
    }

    pub(super) fn check(&self) -> Option<bool> {
        match self.control {
            Control::Check(on) => Some(on),
            _ => None,
        }
    }

    /// Which keys a phone shows.
    pub(super) fn keys(&self) -> &'static str {
        match self.control {
            Control::Number => "numeric",
            _ => "text",
        }
    }

    pub(super) fn invalid(&self) -> bool {
        self.problem.is_some()
    }
}

#[derive(Default)]
pub(crate) struct Value {
    pub(crate) id: String,
    /// What the forms send.
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) place: Place,
    /// Whether this one stands in the table of the ARC limits.
    pub(crate) arc: bool,
    pub(crate) shown: String,
    /// What the draft makes of it.
    pub(crate) drafted: Option<String>,
    /// Whether it can change.
    pub(crate) change: bool,
    pub(crate) field: Option<Field>,
}

impl Value {
    pub(crate) fn new(place: Place, name: &str, label: &str, shown: String) -> Self {
        Self {
            // A dot would end the name in a selector.
            id: format!("{ID}{}", name.replace('.', "-")),
            name: name.into(),
            label: label.into(),
            place,
            arc: false,
            shown,
            drafted: None,
            change: false,
            field: None,
        }
    }

    /// The texts that belong to the field.
    pub(super) fn described(&self, field: &Field) -> String {
        let id = &self.id;
        match field.problem {
            Some(_) => format!("{id}-error {id}-hint"),
            None => format!("{id}-hint"),
        }
    }

    pub(super) fn href(&self) -> String {
        let page = href(&format!("{}?name=", self.place.change), &self.name);
        match self.arc {
            true => format!("{page}&arc=on"),
            false => page,
        }
    }
}

#[derive(Template)]
#[template(path = "value.html")]
struct Cell {
    value: Value,
}

#[derive(Template)]
#[template(path = "setting.html")]
struct SettingPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    meaning: String,
    /// What counts now.
    state: String,
    value: Value,
    field: Field,
}

/// A field in its cell, or a page with the same form.
pub(crate) fn change(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    mut value: Value,
    field: Field,
    [meaning, state]: [String; 2],
) -> Response {
    if frame.site.shape == Shape::Cell {
        value.field = Some(field);
        return page(status, &Cell { value });
    }
    let page_data = SettingPage {
        nav: nav(found, None, false),
        step: Some(Step::Configure),
        meaning,
        state,
        value,
        field,
        frame,
    };
    page(status, &page_data)
}

#[derive(Template)]
#[template(path = "saved.html")]
struct Saved<'a> {
    frame: Frame<'a>,
    value: Value,
    /// The same setting elsewhere on the page.
    others: Vec<Value>,
}

/// A value after its draft changed, for its cell, with the bar of the draft.
pub(crate) fn saved(frame: Frame<'_>, value: Value, others: Vec<Value>) -> Response {
    let page_data = Saved {
        frame,
        value,
        others,
    };
    page(StatusCode::OK, &page_data)
}
