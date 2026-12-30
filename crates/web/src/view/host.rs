//! The host itself: for now the parameters of its ZFS module.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::{Problem, listed};
use super::nav::{Branch, nav};
use super::setting::{self, Control, Field, Place, Value};
use super::{Frame, page, unreadable};
use crate::messages::PARAMETER_RISK;
use zino_core::discovery::Discovery;
use zino_core::format::{iec, percent};
use zino_core::parameter::change::{ARC_MAX, ARC_MIN, Changes, Kind, NO_START};
use zino_core::parameter::{Limits, Module, Parameter, Source, number};

const PLACE: Place = Place {
    home: "/host",
    change: "/host/change",
    remove: "/host/remove",
};

#[derive(Template)]
#[template(path = "host.html")]
struct Host<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    notes: Vec<String>,
    limits: Vec<Limit>,
    /// Those that this person marked, in the order of the file, and all others.
    favorites: Vec<Row>,
    rows: Vec<Row>,
    /// Whether a mark can be saved.
    starring: bool,
    search: &'a str,
    count: String,
    /// Why no parameter can change here.
    denied: Option<String>,
    risk: &'static str,
}

/// One limit of the ARC beside the parameter that asks for it.
struct Limit {
    label: &'static str,
    /// What ZFS uses.
    size: String,
    share: Option<String>,
    row: Row,
}

/// One setting with everything that says where it comes from.
#[derive(Default)]
pub(super) struct Row {
    pub(super) name: String,
    pub(super) value: Value,
    /// The other words of a selection.
    pub(super) others: String,
    /// ZFS uses another limit of the ARC.
    pub(super) ignored: bool,
    pub(super) saved: String,
    /// How much of the memory a saved limit is.
    pub(super) share: Option<String>,
    /// The saved value does not run yet.
    pub(super) pending: bool,
    pub(super) source: String,
    /// Zino does not know what sets the value.
    pub(super) unclear: bool,
    /// When a change counts, if not at once.
    pub(super) effect: &'static str,
    pub(super) meaning: String,
    pub(super) favorite: bool,
    /// Whether the search finds it.
    pub(super) found: bool,
}

pub(crate) fn source(source: &Source) -> &str {
    match source {
        Source::File(path) => path,
        Source::CommandLine => "kernel command line",
    }
}

/// How much of the memory a limit is, if ZFS says how much there is.
pub(crate) fn share(bytes: u64, memory: Option<u64>) -> Option<String> {
    let share = match percent(bytes, memory.filter(|memory| *memory > 0)?) {
        none if none == "0" => "less than 0.1".into(),
        share => share,
    };
    Some(format!("{share} % of memory"))
}

/// A size as it is entered, or what else stands there.
fn sized(value: &str) -> String {
    let bytes = number(value).and_then(|n| u64::try_from(n).ok());
    match bytes {
        None => value.into(),
        Some(0) => "0".into(),
        Some(bytes) => iec(bytes),
    }
}

/// The running value of a parameter and what the draft makes of it. The table of the ARC limits
/// shows sizes, the list of all parameters the exact numbers.
pub(crate) fn value(parameter: &Parameter, draft: &Changes, arc: bool) -> Value {
    let shown = |value: &str| match arc {
        true => sized(value),
        false => value.into(),
    };
    let name = &parameter.name;
    let running = shown(parameter.current().unwrap_or("unreadable"));
    let drafted = draft.get(name).map(|value| match value {
        Some(value) => shown(value),
        None => "Reset".into(),
    });
    let mut value = Value::new(PLACE, name, name, running);
    if arc {
        value.id = format!("{}arc-{name}", setting::ID);
    }
    Value {
        arc,
        drafted,
        change: parameter.editable().is_ok(),
        ..value
    }
}

/// A parameter that the module does not have any more.
pub(crate) fn missing(name: &str) -> Value {
    Value::new(PLACE, name, name, "unknown".into())
}

/// Its row, to take it out of the draft.
fn gone(name: &str, wanted: Option<&str>) -> Row {
    Row {
        name: name.into(),
        value: Value {
            drafted: Some(wanted.unwrap_or("Reset").into()),
            ..missing(name)
        },
        found: true,
        ..Row::default()
    }
}

impl Row {
    fn star(&self) -> &'static str {
        match self.favorite {
            true => "★",
            false => "☆",
        }
    }

    /// What its button makes of the mark.
    fn turned(&self) -> &'static str {
        match self.favorite {
            true => "off",
            false => "on",
        }
    }

    fn new(parameter: &Parameter, value: Value, search: &str) -> Self {
        let saved = parameter.saved.as_ref();
        let source = saved.map(|saved| saved.source.as_ref().map_or("unclear", source));
        let mut row = Self {
            name: parameter.name.clone(),
            value,
            others: parameter.others().join(" "),
            ignored: false,
            saved: saved.map(|saved| saved.value.clone()).unwrap_or_default(),
            share: None,
            pending: parameter.pending().is_some(),
            source: source.unwrap_or_default().into(),
            unclear: saved.is_some_and(|saved| saved.source.is_none()),
            effect: match parameter.changeable {
                true => "",
                false => "after a restart",
            },
            meaning: parameter.meaning.clone().unwrap_or_default(),
            favorite: false,
            found: true,
        };
        // The search field finds the same words in the text of the row.
        let drafted = row.value.drafted.as_deref().unwrap_or_default();
        let text = [&row.name, &row.value.shown, drafted, &row.others];
        let text = text
            .into_iter()
            .chain([&*row.saved, &row.source, &row.meaning]);
        let text = text.map(|part| part.to_lowercase());
        let later = if row.pending { "after a restart" } else { "" };
        let text = text
            .chain([row.effect.into(), later.into()])
            .collect::<Vec<_>>()
            .join(" ");
        let search = search.to_lowercase();
        row.found = search.split_whitespace().all(|word| text.contains(word));
        row
    }
}

fn limit(
    module: &Module,
    name: &str,
    label: &'static str,
    of: fn(&Limits) -> u64,
    draft: &Changes,
) -> Option<Limit> {
    let parameter = module.parameter(name)?;
    let used = module.limits.as_ref().ok().map(of);
    let memory = module.memory();
    let asked = parameter.current().and_then(number);
    let mut row = Row::new(parameter, value(parameter, draft, true), "");
    row.ignored = asked
        .zip(used)
        .is_some_and(|(asked, used)| asked != 0 && asked != i128::from(used));
    let saved = number(&row.saved).and_then(|n| u64::try_from(n).ok());
    let saved = saved.filter(|bytes| *bytes > 0);
    row.share = saved.and_then(|bytes| share(bytes, memory));
    row.saved = sized(&row.saved);
    Some(Limit {
        label,
        size: used.map_or("unknown".into(), iec),
        share: used.and_then(|bytes| share(bytes, memory)),
        row,
    })
}

pub(crate) fn host(
    found: &Discovery,
    frame: Frame<'_>,
    module: &Module,
    search: &str,
    draft: &Changes,
    change: Result<(), String>,
    (marked, starring): (&[String], bool),
) -> Response {
    let notes = [
        (
            module.parameters.as_ref().err(),
            "the parameters of the ZFS module",
        ),
        (module.limits.as_ref().err(), "the limits of the ARC"),
        (module.saved.as_ref(), "the saved values"),
        (module.meanings.as_ref(), "the meaning of the parameters"),
    ];
    let notes = notes.into_iter();
    let notes = notes.filter_map(|(error, what)| Some(unreadable(what, *error?)));
    let limits = [
        limit(module, ARC_MAX, "Maximum", |limits| limits.max, draft),
        limit(module, ARC_MIN, "Minimum", |limits| limits.min, draft),
    ];
    let mut limits: Vec<_> = limits.into_iter().flatten().collect();
    let all = module.parameters.iter().flatten();
    let row = |parameter| Row::new(parameter, value(parameter, draft, false), search);
    let mut rows: Vec<_> = all.map(row).collect();
    if change.is_err() {
        let limits = limits.iter_mut().map(|limit| &mut limit.row);
        for row in rows.iter_mut().chain(limits) {
            row.value.change = false;
        }
    }
    let gone = draft
        .iter()
        .filter(|(name, _)| module.parameter(name).is_none())
        .map(|(name, wanted)| gone(name, wanted.as_deref()));
    rows.extend(gone);
    // What someone set on this host comes first; both parts keep the order of the names.
    rows.sort_by_key(|row| row.saved.is_empty());
    let matching = rows.iter().filter(|row| row.found).count();
    let count = format!("{matching} of {}", rows.len());
    // A name that this module does not have stays in the file.
    let place = |row: &Row| marked.iter().position(|name| *name == row.name);
    let (mut favorites, rows): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|row| place(row).is_some());
    favorites.sort_by_key(place);
    for row in &mut favorites {
        row.favorite = true;
    }
    page(
        StatusCode::OK,
        &Host {
            nav: nav(found, None, false),
            notes: notes.collect(),
            limits,
            count,
            favorites,
            rows,
            starring,
            search,
            denied: change.err(),
            risk: PARAMETER_RISK,
            frame,
        },
    )
}

/// The field for one parameter, with what its page says about it.
pub(crate) fn field(
    module: &Module,
    parameter: &Parameter,
    text: String,
    problem: Option<Problem>,
) -> (Field, [String; 2]) {
    let mut state = format!("Running: {}.", parameter.current().unwrap_or("unknown"));
    if let Some(saved) = &parameter.saved {
        let from = saved.source.as_ref();
        let from = from.map(|from| format!(" in {}", source(from)));
        state += &format!(" Saved: {}{}.", saved.value, from.unwrap_or_default());
    }
    let name = &parameter.name;
    let limit = [ARC_MAX, ARC_MIN].contains(&name.as_str());
    let (control, mut hint) = match parameter.kind() {
        _ if limit => (Control::Text, limit_hint(module.memory())),
        Kind::Text => (Control::Text, String::new()),
        Kind::Choice(_) => {
            let [words, fails] = parameter.words();
            let mut refused = Vec::new();
            if !fails.is_empty() {
                refused.push(format!(
                    "Not offered: {}. Each {NO_START}.",
                    fails.join(", ")
                ));
                if let [only] = &words[..] {
                    refused.push(format!("Only {only} is left."));
                }
            }
            let words = words.into_iter().map(|word| (word.clone(), word));
            let choices = listed(&text, words.collect());
            (Control::Choice(choices), refused.join(" "))
        }
        Kind::Number { signed } => {
            let range = match parameter.range {
                Some((least, most)) => format!("From {least} to {most}."),
                None if signed => "A whole number, which may be negative.".into(),
                None => "A whole number, 0 or more.".into(),
            };
            // A minus is missing on the numeric keys of a phone.
            let control = if signed {
                Control::Text
            } else {
                Control::Number
            };
            (control, range)
        }
    };
    if !parameter.changeable {
        hint += " A change counts only after a restart.";
    }
    let own = module.own().is_ok_and(|own| own.contains_key(name));
    if own && !limit {
        hint += " Reset takes the line of Zino away.";
    }
    let field = Field {
        control,
        value: text,
        hint: hint.trim_start().into(),
        reset: own,
        problem,
    };
    (
        field,
        [parameter.meaning.clone().unwrap_or_default(), state],
    )
}

fn limit_hint(memory: Option<u64>) -> String {
    let (example, memory) = match memory {
        Some(size) => (
            "4G or 50%",
            format!(
                " of the {} of memory. ZFS stores bytes, so set it again after an upgrade of the memory",
                iec(size)
            ),
        ),
        None => ("4G", String::new()),
    };
    format!(
        "For example {example}{memory}. Without a unit it counts as GiB. Without a value, ZFS chooses at the next start."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use zino_core::parameter::Saved;

    #[test]
    fn the_search_finds_what_the_page_shows() {
        let parameter = Parameter {
            name: "zfs_arc_max".into(),
            running: Some("0".into()),
            changeable: true,
            range: None,
            meaning: Some("Maximum ARC size".into()),
            saved: Some(Saved {
                value: "5".into(),
                source: None,
            }),
        };
        let row = |parameter: &Parameter, search| {
            Row::new(parameter, value(parameter, &Changes::new(), false), search)
        };
        let found = |search| row(&parameter, search).found;
        assert!(found("after a restart") && found("unclear maximum") && !found("ignored"));
        let settled = Parameter {
            running: Some("5".into()),
            ..parameter.clone()
        };
        assert!(!row(&settled, "after a restart").found);
    }

    #[test]
    fn a_limit_that_zfs_does_not_use_is_marked() {
        for (running, ignored) in [("0", false), ("1000", true), ("2097152", false)] {
            let module = Module {
                parameters: Ok(vec![Parameter {
                    name: "zfs_arc_max".into(),
                    running: Some(running.into()),
                    changeable: true,
                    range: None,
                    meaning: None,
                    saved: None,
                }]),
                limits: Ok(Limits {
                    min: 0,
                    max: 2 << 20,
                    memory: None,
                }),
                meanings: None,
                saved: None,
                configuration: Ok(Vec::new()),
                command_line: Ok(String::new()),
                boots_from_zfs: Ok(false),
            };
            let none = Changes::new();
            let found = limit(&module, ARC_MAX, "Maximum", |limits| limits.max, &none).unwrap();
            assert_eq!(found.row.ignored, ignored, "{running}");
            assert_eq!(found.size, "2.0 MiB");
            assert_eq!(found.share, None);

            // Without a number for the memory there is no percentage.
            let parameter = module.parameter(ARC_MAX).unwrap();
            let (field, _) = field(&module, parameter, String::new(), None);
            assert!(!field.hint.contains('%'), "{}", field.hint);
        }
    }

    #[test]
    fn a_limit_is_also_a_share_of_the_memory() {
        for (bytes, text) in [
            (3 << 30, "50 % of memory"),
            (2045 << 20, "33.3 % of memory"),
            (1000, "less than 0.1 % of memory"),
        ] {
            assert_eq!(share(bytes, Some(6 << 30)).as_deref(), Some(text));
        }
        assert_eq!(share(1, None), None);
        assert_eq!(share(1, Some(0)), None);
    }
}
