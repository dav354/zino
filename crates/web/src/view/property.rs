//! The form for one or several property changes, as a page or in the dialog.

use std::collections::BTreeMap;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::{self, Field, Problem, listed, size};
use super::nav::{Branch, nav};
use super::{Frame, Step, page};
use crate::messages::source;
use crate::preview::shell;
use zino_core::change::{
    PropertyAction, PropertyChange, Setting, all_settings, can_rewrite, keeps_birth_times,
    rewrite_args,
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
    command: String,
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
    existing: Option<Existing>,
    apply_existing: bool,
    others: Vec<Field>,
    /// Whether the further properties are the point of the form.
    open: bool,
    problem: Option<Problem>,
}

/// `value` as the form shows it: sizes with units and an unset limit as `none`.
fn display(setting: Setting, value: &str) -> String {
    match setting {
        Setting::Compression | Setting::Atime | Setting::Sync => value.into(),
        limit if !limit.inheritable() && value == "0" => "none".into(),
        _ => size(value),
    }
}

/// The native command for `action`, with `{}` in place of a value.
fn command(dataset: &str, setting: Setting, action: PropertyAction) -> String {
    let plan = PropertyChange {
        dataset: dataset.into(),
        setting,
        action,
        rows: Vec::new(),
    };
    let args = plan.args();
    // Only the dataset can need quotes; the script inserts the value.
    shell(&args).replace(
        &format!("'{}={{}}'", setting.name()),
        &format!("{}={{}}", setting.name()),
    )
}

fn set_command(dataset: &str, setting: Setting) -> String {
    command(dataset, setting, PropertyAction::Set("{}".into()))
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
    let way = |value, label, action| Way {
        value,
        label,
        command: command(dataset, setting, action),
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
        inherit: setting.inheritable().then(|| {
            way(
                "inherit",
                inherit_label(settable, dataset, setting),
                PropertyAction::Inherit,
            )
        }),
        set: way("set", "Set".into(), PropertyAction::Set("{}".into())),
        reset: overrides.map(|count| {
            way(
                "reset",
                format!("Inherit here and drop {count} override(s) below"),
                PropertyAction::Reset,
            )
        }),
        field: Field {
            value,
            choices,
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
) -> Option<Field> {
    let now = values.values.get(&setting)?;
    let dataset = input.dataset.as_str();
    let value = input.others.get(&setting).cloned().unwrap_or_default();
    let keep = format!("No change, {}", display(setting, &now.value));
    let options = field::options(setting);
    let (choices, placeholder) = if options.is_empty() {
        (Vec::new(), keep)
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
        placeholder,
        hint: field::hint(setting),
        set: set_command(dataset, setting),
        inherit: match setting.inheritable() {
            true => command(dataset, setting, PropertyAction::Inherit),
            false => String::new(),
        },
        ..Field::new(setting.name())
    })
}

/// The offer to change the files of a mounted filesystem that exist, too.
struct Existing {
    label: &'static str,
    /// What runs after the change; empty if something else runs instead.
    command: String,
}

fn existing(found: &Discovery, dataset: &str, setting: Setting) -> Option<Existing> {
    let DatasetKind::Filesystem {
        mounted: true,
        mountpoint,
    } = &found.datasets.as_ref().ok()?.get(dataset)?.kind
    else {
        return None;
    };
    match setting {
        Setting::Compression if can_rewrite(&found.versions) => Some(Existing {
            label: "Also rewrite existing files",
            command: {
                let physical = found
                    .features
                    .as_ref()
                    .is_ok_and(|features| keeps_birth_times(features, dataset));
                let args = rewrite_args(physical, &mountpoint.value);
                shell(&args.into_iter().map(str::to_owned).collect::<Vec<_>>())
            },
        }),
        Setting::Recordsize => Some(Existing {
            label: "Also change existing files, by copying them",
            command: String::new(),
        }),
        _ => None,
    }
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
    let others: Vec<_> = all_settings()
        .filter(|setting| Some(*setting) != input.focused)
        .filter_map(|setting| other(settable, values, input, setting))
        .collect();
    let focused = input
        .focused
        .and_then(|setting| focused(settable, values, input, setting));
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
        open: focused.is_none() || !input.others.is_empty(),
        focused,
        others,
        problem,
        frame,
    };
    page(status, &page_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_live_command_quotes_only_the_dataset() {
        assert_eq!(
            set_command("tank/my data", Setting::Quota),
            "/usr/sbin/zfs set -- quota={} 'tank/my data'"
        );
        assert_eq!(
            command("tank", Setting::Atime, PropertyAction::Reset),
            "/usr/sbin/zfs inherit -r -- atime tank"
        );
    }
}
