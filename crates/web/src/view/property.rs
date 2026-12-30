//! The form for one or several property changes, as a page or in the dialog.

use std::collections::BTreeMap;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::{self, Field, Problem, listed, size};
use super::nav::{Branch, nav};
use super::{Frame, Step, page};
use crate::messages::source;
use crate::preview::{display, shell};
use zino_core::change::{
    PropertyAction, PropertyChange, Setting, all_settings, can_rewrite, keeps_birth_times,
    largest_recordsize, rewrite_args,
};
use zino_core::dataset::{DatasetKind, Settable, Source};
use zino_core::discovery::Discovery;

/// The form for `setting` on `dataset`, or for any of them.
pub(crate) fn href(dataset: &str, setting: Option<Setting>) -> String {
    let base = super::href("/changes/property?dataset=", dataset);
    match setting {
        Some(setting) => format!("{base}&property={}", setting.name()),
        None => base,
    }
}

/// The value of a further field that stands for inheritance; no property takes it.
pub(crate) const INHERIT: &str = "inherit";

/// The submitted values, or what to start from.
pub(crate) struct Input {
    pub(crate) dataset: String,
    pub(crate) focused: Option<Setting>,
    /// `None` until the operator chose one.
    pub(crate) action: Option<PropertyAction>,
    /// A value entered without choosing to set it.
    pub(crate) unused: Option<String>,
    pub(crate) others: BTreeMap<Setting, String>,
    /// Also change the files that exist.
    pub(crate) existing: bool,
}

/// One of the exclusive choices for the focused property.
struct Way {
    value: &'static str,
    label: String,
    checked: bool,
}

struct Focused {
    name: &'static str,
    now: String,
    inherit: Option<Way>,
    set: Way,
    reset: Option<Way>,
    field: Field,
}

#[derive(Template)]
#[template(path = "property.html")]
struct PropertyPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    back_href: String,
    dataset: &'a str,
    focused: Option<Focused>,
    /// The offer to change existing files too.
    existing: Option<&'static str>,
    apply_existing: bool,
    others: Vec<Field>,
    problem: Option<Problem>,
}

/// The choice to inherit `setting`, with what it leads to.
fn inherit_label(settable: &BTreeMap<String, Settable>, dataset: &str, setting: Setting) -> String {
    let plan = PropertyChange::plan(settable, dataset, setting, PropertyAction::Inherit);
    match plan.map(|plan| plan.expected()) {
        Some((Some(value), Source::Inherited(from))) => {
            format!("Inherit {} from {from}", display(setting, &value))
        }
        Some((Some(value), _)) => {
            format!("Inherit {}, the default", display(setting, &value))
        }
        _ => "Inherit the default value".into(),
    }
}

fn focused(
    settable: &BTreeMap<String, Settable>,
    values: &Settable,
    input: &Input,
    setting: Setting,
    largest: u64,
) -> Option<Focused> {
    let now = values.values.get(&setting)?;
    let dataset = input.dataset.as_str();
    let local = now.source == Source::Local;
    // Without a choice, start from what is in effect.
    let chosen = match &input.action {
        Some(PropertyAction::Set(_)) => "set",
        Some(PropertyAction::Inherit) => "inherit",
        Some(PropertyAction::Reset) => "reset",
        None if local || !setting.inheritable() => "set",
        None => "inherit",
    };
    let way = |value, label| Way {
        value,
        label,
        checked: chosen == value,
    };
    let value = match &input.action {
        Some(PropertyAction::Set(value)) => value.clone(),
        _ => input.unused.clone().unwrap_or_else(|| now.value.clone()),
    };
    let options = field::options(setting);
    let (value, choices) = match options.is_empty() {
        true => (display(setting, &value), Vec::new()),
        false => (value.clone(), listed(&value, options)),
    };
    let overrides = PropertyChange::plan(settable, dataset, setting, PropertyAction::Reset)
        .map(|plan| {
            let local =
                |row: &&zino_core::change::Row| row.name != dataset && row.source == Source::Local;
            plan.subtree().filter(local).count()
        })
        .filter(|count| *count > 0);
    Some(Focused {
        name: setting.name(),
        now: format!("{} ({})", display(setting, &now.value), source(&now.source)),
        inherit: setting
            .inheritable()
            .then(|| way("inherit", inherit_label(settable, dataset, setting))),
        set: way("set", "Set".into()),
        reset: overrides.map(|count| {
            way(
                "reset",
                match count {
                    1 => "Inherit here and drop the override below".into(),
                    _ => format!("Inherit here and drop {count} overrides below"),
                },
            )
        }),
        field: Field {
            value,
            choices,
            suggestions: field::suggestions(setting, largest),
            hint: field::hint(setting),
            ..Field::new("value")
        },
    })
}

/// A further property, which stays as it is unless the operator chooses something.
fn other(
    settable: &BTreeMap<String, Settable>,
    values: &Settable,
    input: &Input,
    setting: Setting,
    largest: u64,
) -> Option<Field> {
    let now = values.values.get(&setting)?;
    let dataset = input.dataset.as_str();
    let value = input.others.get(&setting).cloned().unwrap_or_default();
    let keep = format!("No change, {}", display(setting, &now.value));
    let options = field::options(setting);
    let (choices, placeholder) = if options.is_empty() {
        // The list of the others names what the parent has; here only the word is left.
        let inherit = match setting.inheritable() {
            true => format!("{keep}; or {INHERIT}"),
            false => keep,
        };
        (Vec::new(), inherit)
    } else {
        let inherit = inherit_label(settable, dataset, setting);
        let options = [(INHERIT.to_owned(), inherit)].into_iter().chain(options);
        (
            field::choices(&value, keep, options.collect()),
            String::new(),
        )
    };
    Some(Field {
        value: match choices.is_empty() {
            true => size(&value),
            false => value,
        },
        choices,
        suggestions: field::suggestions(setting, largest),
        placeholder,
        hint: field::hint(setting),
        ..Field::new(setting.name())
    })
}

/// Where a filesystem is mounted.
fn mounted<'a>(found: &'a Discovery, dataset: &str) -> Option<&'a str> {
    match &found.datasets.as_ref().ok()?.get(dataset)?.kind {
        DatasetKind::Filesystem {
            mounted: true,
            mountpoint,
        } => Some(&mountpoint.value),
        _ => None,
    }
}

/// The offer to change the files of a mounted filesystem that exist, too.
fn existing(found: &Discovery, dataset: &str, setting: Setting) -> Option<&'static str> {
    mounted(found, dataset)?;
    match setting {
        Setting::Compression if can_rewrite(&found.versions) => Some("Also rewrite existing files"),
        Setting::Recordsize => Some("Also change existing files, by copying them"),
        _ => None,
    }
}

#[derive(Template)]
#[template(path = "commands.html")]
pub(crate) struct Commands {
    pub(crate) commands: String,
}

/// What `changes` would run, unchecked. `rewrite` is given if the existing files change too.
pub(crate) fn commands(
    input: &Input,
    changes: Vec<(Setting, PropertyAction)>,
    rewrite: Option<&Discovery>,
) -> Response {
    let dataset = input.dataset.as_str();
    let chosen = changes.into_iter().filter(|(_, a)| a.value() != Some(""));
    let mut lines: Vec<_> = chosen
        .map(|(setting, action)| {
            let change = PropertyChange {
                dataset: dataset.into(),
                setting,
                action,
                rows: Vec::new(),
            };
            shell(&change.args())
        })
        .collect();
    if let Some(found) = rewrite {
        match mounted(found, dataset).filter(|_| input.focused == Some(Setting::Compression)) {
            Some(at) => {
                let features = found.features.as_ref();
                let physical = features.is_ok_and(|f| keeps_birth_times(f, dataset));
                lines.push(shell(&rewrite_args(physical, at)));
            }
            // Something else runs instead, which only the review can show.
            None => lines.clear(),
        }
    }
    let commands = lines.join("\n");
    page(StatusCode::OK, &Commands { commands })
}

/// Render the form for a dataset that `settable` lists.
pub(crate) fn property(
    found: &Discovery,
    mut frame: Frame<'_>,
    status: StatusCode,
    input: &Input,
    settable: &BTreeMap<String, Settable>,
    values: &Settable,
    problem: Option<Problem>,
) -> Response {
    let largest = largest_recordsize(found, &input.dataset);
    // The form of one property lists others only if they came with it, so that none gets lost.
    let several = input.focused.is_none() || !input.others.is_empty();
    let others = all_settings()
        .filter(|_| several)
        .filter(|setting| Some(*setting) != input.focused)
        .filter_map(|setting| other(settable, values, input, setting, largest))
        .collect();
    let focused = input
        .focused
        .and_then(|setting| focused(settable, values, input, setting, largest));
    frame.path = href(&input.dataset, input.focused);
    let page_data = PropertyPage {
        nav: nav(found, Some(&input.dataset), false),
        step: Some(Step::Configure),
        back_href: super::href("/datasets/", &input.dataset),
        dataset: &input.dataset,
        existing: input
            .focused
            .and_then(|setting| existing(found, &input.dataset, setting)),
        apply_existing: input.existing,
        focused,
        others,
        problem,
        frame,
    };
    page(status, &page_data)
}
