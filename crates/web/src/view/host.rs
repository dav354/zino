//! The host itself: for now the parameters of its ZFS module.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::nav::{Branch, nav};
use super::{Frame, page, unreadable};
use zino_core::discovery::Discovery;
use zino_core::format::iec;
use zino_core::parameter::{Limits, Module, Parameter, Source, number};

#[derive(Template)]
#[template(path = "host.html")]
struct Host<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    notes: Vec<String>,
    limits: Vec<Limit>,
    rows: Vec<Row>,
    search: &'a str,
    count: String,
}

/// One limit of the ARC beside the parameter that asks for it.
struct Limit {
    label: &'static str,
    /// What ZFS uses.
    size: String,
    row: Row,
}

struct Row {
    name: String,
    running: String,
    /// The other words of a selection.
    others: String,
    /// ZFS uses another limit of the ARC.
    ignored: bool,
    saved: String,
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
}

impl Row {
    fn new(parameter: &Parameter, search: &str) -> Self {
        let saved = parameter.saved.as_ref();
        let source = saved.map(|saved| match &saved.source {
            Some(Source::File(path)) => path.as_str(),
            Some(Source::CommandLine) => "kernel command line",
            None => "unclear",
        });
        let mut row = Self {
            name: parameter.name.clone(),
            running: parameter.current().unwrap_or("unreadable").into(),
            others: parameter.others().join(" "),
            ignored: false,
            saved: saved.map(|saved| saved.value.clone()).unwrap_or_default(),
            pending: parameter.pending().is_some(),
            source: source.unwrap_or_default().into(),
            unclear: saved.is_some_and(|saved| saved.source.is_none()),
            effect: match parameter.changeable {
                true => "",
                false => "after a restart",
            },
            meaning: parameter.meaning.clone().unwrap_or_default(),
            found: true,
        };
        // The search field finds the same words in the text of the row.
        let text = [&row.name, &row.running, &row.others, &row.saved];
        let text = text.into_iter().chain([&row.source, &row.meaning]);
        let text = text.map(|part| part.to_lowercase());
        let text = text
            .chain([row.effect.into()])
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
    let all = module.parameters.as_ref().ok()?;
    let parameter = all.iter().find(|parameter| parameter.name == name)?;
    let used = module.limits.as_ref().ok().map(of);
    let asked = parameter.current().and_then(number);
    // The list of all parameters has the exact numbers.
    let mut row = Row::new(parameter, "");
    row.ignored = asked
        .zip(used)
        .is_some_and(|(asked, used)| asked != 0 && asked != i128::from(used));
    for value in [&mut row.running, &mut row.saved] {
        if let Some(size) = number(value).and_then(|n| u64::try_from(n).ok()) {
            *value = if size == 0 { "0".into() } else { iec(size) };
        }
    }
    Some(Limit {
        label,
        size: used.map_or("unknown".into(), iec),
        row,
    })
}

pub(crate) fn host(found: &Discovery, frame: Frame<'_>, module: &Module, search: &str) -> Response {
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
        limit(module, "zfs_arc_max", "Maximum", |limits| limits.max),
        limit(module, "zfs_arc_min", "Minimum", |limits| limits.min),
    ];
    let all = module.parameters.iter().flatten();
    let mut rows: Vec<_> = all.map(|p| Row::new(p, search)).collect();
    // What someone set on this host comes first; both parts keep the order of the names.
    rows.sort_by_key(|row| row.saved.is_empty());
    let matching = rows.iter().filter(|row| row.found).count();
    page(
        StatusCode::OK,
        &Host {
            nav: nav(found, None, false),
            notes: notes.collect(),
            limits: limits.into_iter().flatten().collect(),
            count: format!("{matching} of {}", rows.len()),
            rows,
            search,
            frame,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
        }
    }
}
