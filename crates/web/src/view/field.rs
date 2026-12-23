//! One labelled control of a form, shared by creation and property changes.

use zino_core::change::Setting;
use zino_core::format::{self, size_bytes};

/// Why the submitted values could not be planned.
pub(crate) struct Problem {
    pub(crate) text: String,
    pub(crate) code: &'static str,
}

pub(super) struct Choice {
    pub(super) value: String,
    pub(super) label: String,
    pub(super) selected: bool,
}

pub(super) struct Field {
    pub(super) name: &'static str,
    pub(super) value: String,
    /// Empty for a value to type.
    pub(super) choices: Vec<Choice>,
    pub(super) placeholder: String,
    pub(super) hint: &'static str,
    /// Native commands for the live preview, with `{}` for the value; empty without one.
    pub(super) set: String,
    pub(super) inherit: String,
}

impl Field {
    pub(super) fn new(name: &'static str) -> Self {
        Self {
            name,
            value: String::new(),
            choices: Vec::new(),
            placeholder: String::new(),
            hint: "",
            set: String::new(),
            inherit: String::new(),
        }
    }
}

/// A size in its shortest exact form; anything else stays as entered.
pub(super) fn size(value: &str) -> String {
    size_bytes(value).map_or_else(|| value.into(), format::size)
}

/// Powers of two from 512 up to `largest`, with what a few of them are known for.
pub(super) fn block_sizes(largest: u64, known: &[(u64, &str)]) -> Vec<(String, String)> {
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

/// The values of a list with their labels; empty if the value is typed.
pub(super) fn options(setting: Setting) -> Vec<(String, String)> {
    let same = |values: &[&str]| {
        let pairs = values.iter().map(|v| ((*v).to_owned(), (*v).to_owned()));
        pairs.collect()
    };
    match setting {
        Setting::Compression => same(&["off", "on", "lz4", "zstd"]),
        Setting::Atime => same(&["on", "off"]),
        Setting::Sync => [
            ("standard", "standard, as programs ask"),
            ("always", "always, slow without a log device"),
            ("disabled", "disabled, can lose confirmed writes"),
        ]
        .map(|(value, label)| (value.to_owned(), label.to_owned()))
        .into(),
        Setting::Recordsize => block_sizes(
            1 << 20,
            &[
                (8 << 10, "PostgreSQL"),
                (16 << 10, "MySQL"),
                (128 << 10, "the default"),
                (1 << 20, "large files"),
            ],
        ),
        Setting::Quota
        | Setting::Reservation
        | Setting::DefaultUserQuota
        | Setting::DefaultGroupQuota => Vec::new(),
    }
}

pub(super) fn hint(setting: Setting) -> &'static str {
    match setting {
        Setting::Compression => "Applies to data written later.",
        Setting::Atime => "Records each read as an access time.",
        Setting::Recordsize => "Largest block of a file. Applies to new files.",
        Setting::Sync => "When a write counts as safely stored.",
        Setting::Quota => "Limit including snapshots, for example 500G or 1.5T. none removes it.",
        Setting::Reservation => "Guaranteed space, for example 100G. none removes it.",
        Setting::DefaultUserQuota => {
            "Limit for each user without a quota of their own, for example 50G. none removes it."
        }
        Setting::DefaultGroupQuota => {
            "Limit for each group without a quota of its own, for example 500G. none removes it."
        }
    }
}

/// A list that starts with `first` for the empty value.
pub(super) fn choices(value: &str, first: String, options: Vec<(String, String)>) -> Vec<Choice> {
    let first = std::iter::once((String::new(), first));
    listed(value, first.chain(options).collect())
}

/// `options` with `value` selected.
pub(super) fn listed(value: &str, options: Vec<(String, String)>) -> Vec<Choice> {
    // Keep an unsupported submitted value visible instead of replacing it.
    let unknown = (!value.is_empty() && !options.iter().any(|(option, _)| option == value))
        .then(|| (value.to_owned(), value.to_owned()));
    options
        .into_iter()
        .chain(unknown)
        .map(|(option, label)| Choice {
            selected: option == value,
            value: option,
            label,
        })
        .collect()
}
