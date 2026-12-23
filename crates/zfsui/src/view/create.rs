//! The form that starts a dataset creation, as a page or in the dialog.

use std::collections::BTreeMap;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::{Branch, Frame, Step, nav, page};
use crate::change::{SETTINGS, Setting};
use crate::dataset::Settable;
use crate::discovery::Discovery;
use crate::format::iec;
use crate::preview::create::{PRESETS, Preset};

/// Where a creation below `dataset` starts.
pub(crate) fn href(dataset: &str) -> String {
    super::href("/changes/create?dataset=", dataset)
}

/// The values of a creation form, new or already submitted.
pub(crate) struct Input {
    pub(crate) dataset: String,
    pub(crate) name: String,
    pub(crate) preset: Preset,
    pub(crate) size: String,
    pub(crate) block_size: String,
    pub(crate) encrypted: bool,
    pub(crate) values: BTreeMap<Setting, String>,
}

/// Why the submitted values could not be planned.
pub(crate) struct Problem {
    pub(crate) text: String,
    pub(crate) code: &'static str,
}

struct Choice {
    value: String,
    label: String,
    selected: bool,
}

struct Field {
    name: &'static str,
    value: String,
    /// Empty for a value to type.
    choices: Vec<Choice>,
    hint: &'static str,
}

struct PresetChoice {
    id: &'static str,
    label: &'static str,
    pressed: bool,
}

#[derive(Template)]
#[template(path = "create.html")]
struct CreatePage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    back_href: String,
    input: &'a Input,
    presets: Vec<PresetChoice>,
    /// What the chosen preset proposes, in native names.
    proposal: String,
    common: Vec<Field>,
    advanced: Vec<Field>,
    /// Whether an advanced property already has a value the operator should see.
    open: bool,
    problem: Option<Problem>,
}

fn size(value: &str) -> String {
    value.parse().map_or_else(|_| value.into(), iec)
}

fn field(setting: Setting, input: &Input, parent: Option<&Settable>) -> Field {
    let value = input.values.get(&setting).cloned().unwrap_or_default();
    let inherited = parent
        .and_then(|p| p.values.get(&setting))
        .map_or("unknown", |p| p.value.as_str());
    let options: Vec<String> = match setting {
        Setting::Compression => ["off", "on", "lz4", "zstd"].map(String::from).into(),
        Setting::Atime => ["on", "off"].map(String::from).into(),
        Setting::Recordsize => (9..=20).map(|power| (1u64 << power).to_string()).collect(),
        Setting::Quota | Setting::Reservation => Vec::new(),
    };
    let label = |value: &str| match setting {
        Setting::Recordsize => size(value),
        _ => value.to_owned(),
    };
    let mut choices = Vec::new();
    if !options.is_empty() {
        // Keep an unsupported submitted value visible instead of replacing it.
        let unknown = (!value.is_empty() && !options.contains(&value)).then(|| value.clone());
        choices.push(Choice {
            value: String::new(),
            label: format!("Inherit {}", label(inherited)),
            selected: value.is_empty(),
        });
        choices.extend(options.into_iter().chain(unknown).map(|option| Choice {
            label: label(&option),
            selected: option == value,
            value: option,
        }));
    }
    Field {
        name: setting.name(),
        value,
        choices,
        hint: match setting {
            Setting::Compression => "Applies to data written later.",
            Setting::Atime => "Records each read as an access time.",
            Setting::Recordsize => "Largest block of a file. Large files read faster with 1.0 MiB.",
            Setting::Quota => "Limit in bytes, including snapshots. Empty: no limit.",
            Setting::Reservation => "Guaranteed bytes. Empty: none.",
        },
    }
}

fn proposal(preset: &Preset) -> String {
    let values: Vec<_> = preset
        .values
        .iter()
        .map(|(setting, value)| match setting {
            Setting::Recordsize => format!("recordsize={}", size(value)),
            _ => format!("{}={value}", setting.name()),
        })
        .chain(
            preset
                .block_size
                .map(|b| format!("volblocksize={}", iec(b))),
        )
        .collect();
    match values.as_slice() {
        [] => "This preset sets nothing. Every property follows the parent.".into(),
        _ => format!(
            "This preset proposes {}. You can change it below.",
            values.join(" and ")
        ),
    }
}

/// Render the form. `parent` supplies the values a child would inherit.
pub(crate) fn create(
    found: &Discovery,
    mut frame: Frame<'_>,
    status: StatusCode,
    input: &Input,
    parent: Option<&Settable>,
    problem: Option<Problem>,
) -> Response {
    let volume = input.preset.block_size.is_some();
    let (common, advanced) = SETTINGS
        .into_iter()
        .filter(|s| s.applies(volume))
        .partition::<Vec<_>, _>(|s| matches!(s, Setting::Compression | Setting::Quota));
    let fields = |settings: Vec<Setting>| {
        settings
            .into_iter()
            .map(|s| field(s, input, parent))
            .collect()
    };
    let (common, advanced) = (fields(common), fields(advanced));
    let back_href = super::href("/datasets/", &input.dataset);
    frame.path = href(&input.dataset);
    let page_data = CreatePage {
        nav: nav(found, Some(&input.dataset), false),
        step: Some(Step::Configure),
        back_href,
        presets: PRESETS
            .into_iter()
            .map(|p| PresetChoice {
                id: p.id,
                label: p.label,
                pressed: p == input.preset,
            })
            .collect(),
        proposal: proposal(&input.preset),
        common,
        open: advanced.iter().any(|f| !f.value.is_empty()),
        advanced,
        input,
        problem,
        frame,
    };
    page(status, &page_data)
}
