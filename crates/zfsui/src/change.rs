//! Dataset changes shared by `serve` and the helper (ADR 0023).
//!
//! Both sides derive the same targets from a filesystem and volume listing.
//! The helper recomputes them from its own root reading and refuses a plan
//! that disagrees. This module never executes commands.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::dataset::{Dataset, Settable, Source, valid_name};

/// OpenZFS rejects longer names, including the snapshot component.
const MAX_NAME: usize = 255;
/// Record sizes above this need the `large_blocks` pool feature.
const LARGE_BLOCK: u64 = 128 << 10;
/// The largest record size offered, regardless of the host limit.
const MAX_RECORDSIZE: u64 = 1 << 20;

/// One dataset an operation will change, identified by name and GUID.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub name: String,
    pub guid: String,
}

/// `zfs snapshot` of `dataset`, or of it and every descendant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub dataset: String,
    pub recursive: bool,
    /// The part after `@`.
    pub name: String,
    /// Every dataset that gets a snapshot, sorted by name.
    pub targets: Vec<Target>,
}

/// `name` is `root` or below it, compared by component, never by prefix.
pub fn in_subtree(name: &str, root: &str) -> bool {
    name.strip_prefix(root)
        .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
}

/// The part after `@`: the characters OpenZFS allows, never an option.
pub fn valid_component(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.: ".contains(&b))
}

/// The datasets a snapshot of `dataset` covers, or `None` if it is not listed.
pub fn snapshot_targets(
    listed: &BTreeMap<String, Dataset>,
    dataset: &str,
    recursive: bool,
) -> Option<Vec<Target>> {
    listed.get(dataset)?;
    // A BTreeMap iterates in name order, so the targets are sorted.
    Some(
        listed
            .iter()
            .filter(|(name, _)| {
                if recursive {
                    in_subtree(name, dataset)
                } else {
                    *name == dataset
                }
            })
            .map(|(name, d)| Target {
                name: name.clone(),
                guid: d.guid.to_string(),
            })
            .collect(),
    )
}

impl Snapshot {
    /// Plan from a listing, or `None` if the input or listing does not allow it.
    pub fn plan(
        listed: &BTreeMap<String, Dataset>,
        dataset: &str,
        recursive: bool,
        name: &str,
    ) -> Option<Self> {
        let plan = Self {
            dataset: dataset.to_owned(),
            recursive,
            name: name.to_owned(),
            targets: snapshot_targets(listed, dataset, recursive)?,
        };
        plan.well_formed().then_some(plan)
    }

    /// Valid names, unique sorted targets below `dataset`, nothing else.
    pub fn well_formed(&self) -> bool {
        valid_name(&self.dataset)
            && valid_component(&self.name)
            && !self.targets.is_empty()
            && self.targets.windows(2).all(|w| w[0].name < w[1].name)
            && self.targets.iter().all(|t| {
                valid_name(&t.name)
                    && in_subtree(&t.name, &self.dataset)
                    && (self.recursive || t.name == self.dataset)
                    && t.name.len() + 1 + self.name.len() <= MAX_NAME
            })
    }

    /// The full names of the snapshots to create.
    pub fn names(&self) -> Vec<String> {
        self.targets
            .iter()
            .map(|t| format!("{}@{}", t.name, self.name))
            .collect()
    }

    /// One atomic `zfs snapshot` of the explicit list, never `-r` (design).
    pub fn args(&self) -> Vec<String> {
        let mut args = vec!["snapshot".to_owned(), "--".to_owned()];
        args.extend(self.names());
        args
    }
}

/// The properties a reviewed plan may change (design).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    Compression,
    Atime,
    Recordsize,
    Quota,
    Reservation,
}

pub const SETTINGS: [Setting; 5] = [
    Setting::Compression,
    Setting::Atime,
    Setting::Recordsize,
    Setting::Quota,
    Setting::Reservation,
];

impl Setting {
    pub fn name(self) -> &'static str {
        match self {
            Self::Compression => "compression",
            Self::Atime => "atime",
            Self::Recordsize => "recordsize",
            Self::Quota => "quota",
            Self::Reservation => "reservation",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        SETTINGS.into_iter().find(|s| s.name() == name)
    }

    /// Quota and reservation are cleared with `none`, never inherited.
    pub fn inheritable(self) -> bool {
        matches!(self, Self::Compression | Self::Atime | Self::Recordsize)
    }

    /// The canonical form of an accepted value, or `None`.
    pub fn canonical(self, input: &str) -> Option<String> {
        let bytes = || {
            input
                .bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| input.parse::<u64>().ok())
                .flatten()
                .filter(|n| *n > 0 && n.to_string() == input)
        };
        let ok = match self {
            Self::Compression => matches!(input, "off" | "on" | "lz4" | "zstd"),
            Self::Atime => matches!(input, "on" | "off"),
            Self::Recordsize => {
                bytes().is_some_and(|n| n.is_power_of_two() && (512..=MAX_RECORDSIZE).contains(&n))
            }
            Self::Quota | Self::Reservation => input == "none" || bytes().is_some(),
        };
        ok.then(|| input.to_owned())
    }

    /// How OpenZFS reports an accepted value with `-p`.
    pub fn native(self, value: &str) -> String {
        match (self, value) {
            (Self::Quota | Self::Reservation, "none") => "0".into(),
            _ => value.into(),
        }
    }

    /// The pool feature a value needs, if any.
    pub fn feature(self, value: &str) -> Option<&'static str> {
        match (self, value) {
            (Self::Compression, "lz4") => Some("feature@lz4_compress"),
            (Self::Compression, "zstd") => Some("feature@zstd_compress"),
            (Self::Recordsize, n) if n.parse().is_ok_and(|n: u64| n > LARGE_BLOCK) => {
                Some("feature@large_blocks")
            }
            _ => None,
        }
    }
}

/// One dataset's value and source for the property a plan changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub name: String,
    pub guid: String,
    pub value: String,
    pub source: Source,
}

/// `zfs set` or `zfs inherit` of one property on one dataset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyChange {
    pub dataset: String,
    pub setting: Setting,
    /// The new value, or `None` to inherit.
    pub value: Option<String>,
    /// Ancestors, the dataset and its descendants that have the property, by name.
    pub rows: Vec<Row>,
}

/// The rows a change of `setting` on `dataset` depends on, or `None` if it is not listed.
pub fn property_rows(
    settable: &BTreeMap<String, Settable>,
    dataset: &str,
    setting: Setting,
) -> Option<Vec<Row>> {
    settable.get(dataset)?;
    Some(
        settable
            .iter()
            .filter(|(name, _)| in_subtree(dataset, name) || in_subtree(name, dataset))
            .filter_map(|(name, s)| {
                let property = s.values.get(&setting)?;
                Some(Row {
                    name: name.clone(),
                    guid: s.guid.to_string(),
                    value: property.value.clone(),
                    source: property.source.clone(),
                })
            })
            .collect(),
    )
}

impl PropertyChange {
    /// Plan from a fresh reading, or `None` if the input, dataset type or reading does not allow it.
    pub fn plan(
        settable: &BTreeMap<String, Settable>,
        dataset: &str,
        setting: Setting,
        value: Option<&str>,
    ) -> Option<Self> {
        let plan = Self {
            dataset: dataset.to_owned(),
            setting,
            value: value.map(str::to_owned),
            rows: property_rows(settable, dataset, setting)?,
        };
        plan.well_formed().then_some(plan)
    }

    /// Valid names and values, sorted rows related to the dataset, nothing else.
    pub fn well_formed(&self) -> bool {
        let value = match &self.value {
            None => self.setting.inheritable(),
            Some(v) => self.setting.canonical(v).as_deref() == Some(v.as_str()),
        };
        value
            && valid_name(&self.dataset)
            && self.rows.windows(2).all(|w| w[0].name < w[1].name)
            && self.rows.iter().all(|r| {
                valid_name(&r.name)
                    && (in_subtree(&self.dataset, &r.name) || in_subtree(&r.name, &self.dataset))
            })
            && self.target().is_some()
    }

    pub fn target(&self) -> Option<&Row> {
        self.rows.iter().find(|r| r.name == self.dataset)
    }

    /// A received, temporary or unknown source makes the outcome a guess.
    pub fn ambiguous(&self) -> bool {
        self.rows.iter().any(|r| {
            matches!(
                r.source,
                Source::Received | Source::Temporary | Source::Other(_)
            )
        })
    }

    /// Whether applying would change the target's value or source.
    pub fn changes(&self) -> bool {
        let Some(target) = self.target() else {
            return false;
        };
        match &self.value {
            Some(v) => target.source != Source::Local || target.value != self.setting.native(v),
            None => target.source == Source::Local,
        }
    }

    /// What the target should read afterwards. Without a local ancestor the default value is unknown.
    pub fn expected(&self) -> (Option<String>, Source) {
        match &self.value {
            Some(v) => (Some(self.setting.native(v)), Source::Local),
            None => self
                .rows
                .iter()
                .rev()
                .filter(|r| r.name != self.dataset && in_subtree(&self.dataset, &r.name))
                .find(|r| r.source == Source::Local)
                .map_or((None, Source::Default), |r| {
                    (Some(r.value.clone()), Source::Inherited(r.name.clone()))
                }),
        }
    }

    /// The target after the command matches [`Self::expected`] and is the same dataset.
    pub fn verified(&self, after: &[Row]) -> bool {
        let (value, source) = self.expected();
        let (Some(before), Some(now)) =
            (self.target(), after.iter().find(|r| r.name == self.dataset))
        else {
            return false;
        };
        now.guid == before.guid && now.source == source && value.is_none_or(|v| now.value == v)
    }

    /// Descendants whose value follows the target's: no local value between them and it.
    pub fn affected(&self) -> Vec<&Row> {
        if !self.setting.inheritable() {
            return Vec::new();
        }
        self.rows
            .iter()
            .filter(|r| r.name != self.dataset && in_subtree(&r.name, &self.dataset))
            .filter(|r| match &r.source {
                Source::Default => true,
                Source::Inherited(from) => in_subtree(&self.dataset, from),
                _ => false,
            })
            .collect()
    }

    /// One fixed `zfs set` or `zfs inherit`, never recursive.
    pub fn args(&self) -> Vec<String> {
        let name = self.setting.name();
        match &self.value {
            Some(v) => vec![
                "set".into(),
                "--".into(),
                format!("{name}={v}"),
                self.dataset.clone(),
            ],
            None => vec![
                "inherit".into(),
                "--".into(),
                name.into(),
                self.dataset.clone(),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtrees_follow_components() {
        assert!(in_subtree("tank/media", "tank/media"));
        assert!(in_subtree("tank/media/photos", "tank/media"));
        assert!(!in_subtree("tank/media-old", "tank/media"));
        assert!(!in_subtree("tank", "tank/media"));
        assert!(!in_subtree("other/media", "tank/media"));
    }

    #[test]
    fn components_cannot_name_another_dataset_or_option() {
        for ok in ["daily", "2026-12-20_10:00", "a.b c"] {
            assert!(valid_component(ok), "{ok}");
        }
        for bad in ["", "-r", "a/b", "a@b", "a#b", "a\nb", "ä", "a\0"] {
            assert!(!valid_component(bad), "{bad:?}");
        }
    }

    #[test]
    fn only_canonical_values_are_accepted() {
        use Setting::*;
        for (setting, ok) in [
            (Compression, &["off", "on", "lz4", "zstd"][..]),
            (Atime, &["on", "off"]),
            (Recordsize, &["512", "131072", "1048576"]),
            (Quota, &["none", "1", "134217728"]),
            (Reservation, &["none", "16777216"]),
        ] {
            for value in ok {
                assert_eq!(setting.canonical(value).as_deref(), Some(*value), "{value}");
            }
        }
        for (setting, bad) in [
            (Compression, &["gzip", "zstd-19", "LZ4", "", "lz4 "][..]),
            (Atime, &["yes", "relatime"]),
            (
                Recordsize,
                &["256", "12345", "2097152", "128K", "0131072", "-1"],
            ),
            (
                Quota,
                &["0", "-5", "01", "1G", "18446744073709551616", "inherit"],
            ),
            (Reservation, &["", "none ", "1e6"]),
        ] {
            for value in bad {
                assert_eq!(setting.canonical(value), None, "{setting:?} {value:?}");
            }
        }
        assert!(!Quota.inheritable() && !Reservation.inheritable());
        assert_eq!(Quota.native("none"), "0");
        assert_eq!(Recordsize.feature("1048576"), Some("feature@large_blocks"));
        assert_eq!(Recordsize.feature("131072"), None);
        assert_eq!(Compression.feature("on"), None);
    }
}
