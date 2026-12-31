//! The form that starts a dataset creation, as a page or in the dialog.

use std::collections::BTreeMap;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::field::{self, Field, Problem, block_sizes, choices, size};
use super::mountpoint;
use super::nav::{Branch, nav};
use super::share_forms::Sharing;
use super::{Frame, Step, page};
use crate::preview::create::{PRESETS, Preset};
use zino_core::change::{DEFAULT_VOLBLOCKSIZE, SETTINGS, Setting, largest_recordsize};
use zino_core::dataset::Settable;
use zino_core::discovery::Discovery;
use zino_core::format;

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
    pub(crate) mountpoint: String,
    pub(crate) values: BTreeMap<Setting, String>,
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
    /// Permissions and shares of the new filesystem.
    sharing: Option<Sharing>,
    problem: Option<Problem>,
}

fn field(setting: Setting, input: &Input, parent: Option<&Settable>, largest: u64) -> Field {
    let value = input.values.get(&setting).cloned().unwrap_or_default();
    let inherited = parent
        .and_then(|p| p.values.get(&setting))
        .map_or("unknown", |p| p.value.as_str());
    let options = field::options(setting);
    let suggestions = field::suggestions(setting, largest);
    let placeholder = match suggestions.is_empty() {
        true => String::new(),
        false => format!("Inherit {}", size(inherited)),
    };
    let (value, choices) = if options.is_empty() {
        (size(&value), Vec::new())
    } else {
        let choices = choices(&value, format!("Inherit {}", size(inherited)), options);
        (value, choices)
    };
    Field {
        value,
        choices,
        suggestions,
        placeholder,
        hint: match setting {
            Setting::Quota => {
                "Limit including snapshots, for example 500G or 1.5T. Empty: no limit."
            }
            Setting::Reservation => "Guaranteed space, for example 100G. Empty: none.",
            _ => field::hint(setting),
        },
        ..Field::new(setting.name())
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
    sharing: Option<Sharing>,
    problem: Option<Problem>,
) -> Response {
    let volume = input.preset.block_size.is_some();
    let (common, advanced) = SETTINGS
        .into_iter()
        .filter(|s| s.applies(volume))
        .partition::<Vec<_>, _>(|s| matches!(s, Setting::Compression | Setting::Quota));
    let largest = largest_recordsize(found, &input.dataset);
    let fields = |settings: Vec<Setting>| -> Vec<Field> {
        settings
            .into_iter()
            .map(|s| field(s, input, parent, largest))
            .collect()
    };
    let (common, mut advanced) = (fields(common), fields(advanced));
    if !volume {
        let name = format!("{}/{}", input.dataset, input.name);
        advanced.push(mountpoint::field(found, &name, &input.mountpoint));
    }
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
            choices: choices(
                &input.block_size,
                format!("Native default, {}", format::size(DEFAULT_VOLBLOCKSIZE)),
                block_sizes(128 << 10),
            ),
            hint: "Fixed at creation.",
            ..Field::new("volblocksize")
        }),
        common,
        open: advanced.iter().any(|f| !f.value.is_empty()),
        advanced,
        sharing: sharing.filter(|_| !volume),
        input,
        problem,
        frame,
    };
    page(status, &page_data)
}
