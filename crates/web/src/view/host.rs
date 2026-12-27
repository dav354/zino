//! The host itself: for now the parameters of its ZFS module.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::{Choice, Problem, listed};
use super::nav::{Branch, nav};
use super::{Frame, Step, href, page, unreadable};
use crate::messages::PARAMETER_RISK;
use zino_core::discovery::Discovery;
use zino_core::format::{iec, percent};
use zino_core::parameter::change::{ARC_MAX, ARC_MIN, Changes, NO_START};
use zino_core::parameter::{Limits, Module, Parameter, Source, number};

#[derive(Template)]
#[template(path = "host.html")]
struct Host<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    notes: Vec<String>,
    draft: Vec<Drafted>,
    limits: Vec<Limit>,
    rows: Vec<Row>,
    search: &'a str,
    count: String,
    /// Why no parameter can change here.
    denied: Option<String>,
}

/// One limit of the ARC beside the parameter that asks for it.
struct Limit {
    label: &'static str,
    /// What ZFS uses.
    size: String,
    share: Option<String>,
    row: Row,
}

/// A change that nobody applied yet.
pub(crate) struct Drafted {
    name: String,
    running: String,
    wanted: String,
}

pub(crate) fn drafted(module: &Module, changes: Changes) -> Vec<Drafted> {
    let drafted = |(name, value): (String, Option<String>)| Drafted {
        running: module
            .parameter(&name)
            .and_then(Parameter::current)
            .unwrap_or("unknown")
            .into(),
        wanted: value.unwrap_or("Reset".into()),
        name,
    };
    changes.into_iter().map(drafted).collect()
}

struct Row {
    name: String,
    running: String,
    /// The other words of a selection.
    others: String,
    /// ZFS uses another limit of the ARC.
    ignored: bool,
    saved: String,
    /// How much of the memory a saved limit is.
    share: Option<String>,
    /// The module does not run with the saved value.
    pending: bool,
    source: String,
    /// Zino does not know what sets the value.
    unclear: bool,
    /// When a change counts, if not at once.
    effect: &'static str,
    meaning: String,
    /// Whether the search finds it.
    found: bool,
    /// Its form, if it can change.
    change: Option<String>,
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

impl Row {
    fn new(parameter: &Parameter, search: &str) -> Self {
        let saved = parameter.saved.as_ref();
        let source = saved.map(|saved| saved.source.as_ref().map_or("unclear", source));
        let mut row = Self {
            name: parameter.name.clone(),
            running: parameter.current().unwrap_or("unreadable").into(),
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
            found: true,
            change: None,
        };
        // The search field finds the same words in the text of the row.
        let text = [&row.name, &row.running, &row.others, &row.saved];
        let text = text.into_iter().chain([&row.source, &row.meaning]);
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
) -> Option<Limit> {
    let parameter = module.parameter(name)?;
    let used = module.limits.as_ref().ok().map(of);
    let memory = module.memory();
    let asked = parameter.current().and_then(number);
    // The list of all parameters has the exact numbers.
    let mut row = Row::new(parameter, "");
    row.ignored = asked
        .zip(used)
        .is_some_and(|(asked, used)| asked != 0 && asked != i128::from(used));
    let saved = number(&row.saved).and_then(|n| u64::try_from(n).ok());
    let saved = saved.filter(|bytes| *bytes > 0);
    row.share = saved.and_then(|bytes| share(bytes, memory));
    for value in [&mut row.running, &mut row.saved] {
        if let Some(size) = number(value).and_then(|n| u64::try_from(n).ok()) {
            *value = if size == 0 { "0".into() } else { iec(size) };
        }
    }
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
    draft: Vec<Drafted>,
    change: Result<(), String>,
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
        limit(module, ARC_MAX, "Maximum", |limits| limits.max),
        limit(module, ARC_MIN, "Minimum", |limits| limits.min),
    ];
    let all = module.parameters.iter().flatten();
    let row = |parameter: &Parameter| Row {
        change: (change.is_ok() && parameter.editable().is_ok())
            .then(|| href("/host/change?name=", &parameter.name)),
        ..Row::new(parameter, search)
    };
    let mut rows: Vec<_> = all.map(row).collect();
    // What someone set on this host comes first; both parts keep the order of the names.
    rows.sort_by_key(|row| row.saved.is_empty());
    let matching = rows.iter().filter(|row| row.found).count();
    page(
        StatusCode::OK,
        &Host {
            nav: nav(found, None, false),
            notes: notes.collect(),
            draft,
            limits: limits.into_iter().flatten().collect(),
            count: format!("{matching} of {}", rows.len()),
            rows,
            search,
            denied: change.err(),
            frame,
        },
    )
}

/// One field for one parameter.
pub(crate) struct ParameterForm {
    name: String,
    meaning: String,
    value: String,
    /// The words of a selection.
    choices: Vec<Choice>,
    /// Which words are missing, and why.
    refused: String,
    hint: String,
    /// Whether Zino has a line to take away.
    own: bool,
    problem: Option<Problem>,
}

impl ParameterForm {
    pub(crate) fn new(
        parameter: &Parameter,
        value: String,
        own: bool,
        problem: Option<Problem>,
    ) -> Self {
        let mut hint = format!("Running: {}.", parameter.current().unwrap_or("unknown"));
        if let Some(saved) = &parameter.saved {
            let from = saved
                .source
                .as_ref()
                .map(|from| format!(" in {}", source(from)));
            hint += &format!(" Saved: {}{}.", saved.value, from.unwrap_or_default());
        }
        if !parameter.changeable {
            hint += " A change counts only after a restart.";
        }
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
        let choices = match words.is_empty() {
            true => Vec::new(),
            false => {
                let words = words.into_iter().map(|word| (word.clone(), word));
                listed(&value, words.collect())
            }
        };
        Self {
            name: parameter.name.clone(),
            meaning: parameter.meaning.clone().unwrap_or_default(),
            value,
            choices,
            refused: refused.join(" "),
            hint,
            own,
            problem,
        }
    }
}

#[derive(Template)]
#[template(path = "parameter-form.html")]
struct ChangePage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    form: ParameterForm,
    risk: &'static str,
}

pub(crate) fn change(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    form: ParameterForm,
) -> Response {
    let page_data = ChangePage {
        nav: nav(found, None, false),
        step: Some(Step::Configure),
        form,
        risk: PARAMETER_RISK,
        frame,
    };
    page(status, &page_data)
}

struct LimitField {
    label: &'static str,
    name: &'static str,
    value: String,
    hint: String,
}

pub(crate) struct ArcForm {
    fields: [LimitField; 2],
    hint: &'static str,
    problem: Option<Problem>,
}

impl ArcForm {
    pub(crate) fn new(module: &Module, values: [String; 2], problem: Option<Problem>) -> Self {
        let [max, min] = values;
        let limits = module.limits.as_ref().ok();
        let used = |of: fn(&Limits) -> u64| {
            let used = limits.map(|limits| {
                let share = share(of(limits), limits.memory).map(|share| format!(", {share}"));
                format!("In use: {}{}.", iec(of(limits)), share.unwrap_or_default())
            });
            used.unwrap_or_default()
        };
        let known = module.memory();
        let memory = known.map(|size| format!(" The host has {} of memory.", iec(size)));
        let fields = [
            LimitField {
                label: "Maximum",
                name: "max",
                value: max,
                hint: used(|limits| limits.max) + &memory.unwrap_or_default(),
            },
            LimitField {
                label: "Minimum",
                name: "min",
                value: min,
                hint: used(|limits| limits.min),
            },
        ];
        let hint = match known {
            Some(_) => {
                "For example 4G or 50%. Without a unit it counts as GiB. ZFS stores bytes: if the host gets more memory, set the limit again."
            }
            None => "For example 4G. Without a unit it counts as GiB.",
        };
        Self {
            fields,
            hint,
            problem,
        }
    }
}

#[derive(Template)]
#[template(path = "arc.html")]
struct ArcPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    form: ArcForm,
}

pub(crate) fn arc(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    form: ArcForm,
) -> Response {
    let page_data = ArcPage {
        nav: nav(found, None, false),
        step: Some(Step::Configure),
        form,
        frame,
    };
    page(status, &page_data)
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
        let found = |search| Row::new(&parameter, search).found;
        assert!(found("after a restart") && found("unclear maximum") && !found("ignored"));
        let settled = Parameter {
            running: Some("5".into()),
            ..parameter.clone()
        };
        assert!(!Row::new(&settled, "after a restart").found);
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
            let found = limit(&module, "zfs_arc_max", "Maximum", |limits| limits.max).unwrap();
            assert_eq!(found.row.ignored, ignored, "{running}");
            assert_eq!(found.size, "2.0 MiB");
            assert_eq!(found.share, None);

            // Without a number for the memory there is no percentage.
            let form = ArcForm::new(&module, Default::default(), None);
            assert!(!form.hint.contains('%'));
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
