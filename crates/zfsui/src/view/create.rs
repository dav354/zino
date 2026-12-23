//! The form that starts a dataset creation, as a page or in the dialog.

use std::collections::BTreeMap;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::{Branch, Frame, Step, nav, page};
use crate::change::{DEFAULT_VOLBLOCKSIZE, SETTINGS, Setting};
use crate::dataset::Settable;
use crate::discovery::Discovery;
use crate::format::{self, size_bytes};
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
    /// Volumes only.
    block_size: Option<Field>,
    common: Vec<Field>,
    advanced: Vec<Field>,
    /// Whether an advanced property already has a value the operator should see.
    open: bool,
    problem: Option<Problem>,
}

/// A size in its shortest exact form; anything else stays as entered.
fn size(value: &str) -> String {
    size_bytes(value).map_or_else(|| value.into(), format::size)
}

/// Powers of two from 512 up to `largest`, with what a few of them are known for.
fn block_sizes(largest: u64, known: &[(u64, &str)]) -> Vec<(String, String)> {
    std::iter::successors(Some(512), |n| Some(n * 2))
        .take_while(|n| *n <= largest)
        .map(|n| {
            let label = match known.iter().find(|(size, _)| *size == n) {
                Some((_, note)) => format!("{}, {note}", format::size(n)),
                None => format::size(n),
            };
            (n.to_string(), label)
        })
        .collect()
}

/// A list that starts with `first` for the empty value.
fn choices(value: &str, first: String, options: Vec<(String, String)>) -> Vec<Choice> {
    // Keep an unsupported submitted value visible instead of replacing it.
    let unknown = (!value.is_empty() && !options.iter().any(|(option, _)| option == value))
        .then(|| (value.to_owned(), value.to_owned()));
    std::iter::once((String::new(), first))
        .chain(options)
        .chain(unknown)
        .map(|(option, label)| Choice {
            selected: option == value,
            value: option,
            label,
        })
        .collect()
}

fn field(setting: Setting, input: &Input, parent: Option<&Settable>) -> Field {
    let value = input.values.get(&setting).cloned().unwrap_or_default();
    let inherited = parent
        .and_then(|p| p.values.get(&setting))
        .map_or("unknown", |p| p.value.as_str());
    let same = |values: &[&str]| {
        let pairs = values.iter().map(|v| ((*v).to_owned(), (*v).to_owned()));
        pairs.collect()
    };
    let options = match setting {
        Setting::Compression => same(&["off", "on", "lz4", "zstd"]),
        Setting::Atime => same(&["on", "off"]),
        Setting::Recordsize => block_sizes(
            1 << 20,
            &[
                (8 << 10, "PostgreSQL"),
                (16 << 10, "MySQL"),
                (128 << 10, "the default"),
                (1 << 20, "large files"),
            ],
        ),
        Setting::Quota | Setting::Reservation => Vec::new(),
    };
    let (value, choices) = if options.is_empty() {
        (size(&value), Vec::new())
    } else {
        let choices = choices(&value, format!("Inherit {}", size(inherited)), options);
        (value, choices)
    };
    Field {
        name: setting.name(),
        value,
        choices,
        hint: match setting {
            Setting::Compression => "Applies to data written later.",
            Setting::Atime => "Records each read as an access time.",
            Setting::Recordsize => "Largest block of a file. Applies to new files.",
            Setting::Quota => {
                "Limit including snapshots, for example 500G or 1.5T. Empty: no limit."
            }
            Setting::Reservation => "Guaranteed space, for example 100G. Empty: none.",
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
                .map(|b| format!("volblocksize={}", format::size(b))),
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
        block_size: volume.then(|| Field {
            name: "volblocksize",
            value: String::new(),
            choices: choices(
                &input.block_size,
                format!("Native default, {}", format::size(DEFAULT_VOLBLOCKSIZE)),
                block_sizes(128 << 10, &[]),
            ),
            hint: "Fixed at creation.",
        }),
        common,
        open: advanced.iter().any(|f| !f.value.is_empty()),
        advanced,
        input,
        problem,
        frame,
    };
    page(status, &page_data)
}
