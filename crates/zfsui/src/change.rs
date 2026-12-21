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
    /// Inherit on every descendant too, removing their local values.
    #[serde(default)]
    pub recursive: bool,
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
            recursive: false,
            rows: property_rows(settable, dataset, setting)?,
        };
        plan.well_formed().then_some(plan)
    }

    /// Plan removing local values of `setting` from `dataset` and every descendant.
    pub fn reset(
        settable: &BTreeMap<String, Settable>,
        dataset: &str,
        setting: Setting,
    ) -> Option<Self> {
        Some(Self {
            recursive: true,
            ..Self::plan(settable, dataset, setting, None)?
        })
    }

    /// The dataset and its descendants.
    pub fn subtree(&self) -> impl Iterator<Item = &Row> {
        self.rows
            .iter()
            .filter(|r| in_subtree(&r.name, &self.dataset))
    }

    /// Valid names and values, sorted rows related to the dataset, nothing else.
    pub fn well_formed(&self) -> bool {
        let value = match &self.value {
            None => self.setting.inheritable(),
            Some(v) => !self.recursive && self.setting.canonical(v).as_deref() == Some(v.as_str()),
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
                Source::Received | Source::Temporary | Source::None | Source::Other(_)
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
            None if self.recursive => self.subtree().any(|r| r.source == Source::Local),
            None => target.source == Source::Local,
        }
    }

    /// A pool root has no parent from which to read the default value.
    pub fn expected(&self) -> (Option<String>, Source) {
        match &self.value {
            Some(v) => (Some(self.setting.native(v)), Source::Local),
            None => self
                .rows
                .iter()
                .rev()
                .find(|r| r.name != self.dataset && in_subtree(&self.dataset, &r.name))
                .map_or((None, Source::Default), |r| {
                    (Some(r.value.clone()), child_source(&r.name, &r.source))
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
        now.guid == before.guid
            && now.source == source
            && value.is_none_or(|v| now.value == v)
            && (!self.recursive
                || self
                    .subtree()
                    .map(|r| (&r.name, &r.guid, &now.source, &now.value))
                    .eq(after
                        .iter()
                        .filter(|r| in_subtree(&r.name, &self.dataset))
                        .map(|r| (&r.name, &r.guid, &r.source, &r.value))))
    }

    /// Descendants whose value follows the target's: no local value between them and it.
    pub fn affected(&self) -> Vec<&Row> {
        if !self.setting.inheritable() {
            return Vec::new();
        }
        self.rows
            .iter()
            .filter(|r| r.name != self.dataset && in_subtree(&r.name, &self.dataset))
            .filter(|r| {
                self.recursive
                    || match &r.source {
                        Source::Default => true,
                        Source::Inherited(from) => in_subtree(&self.dataset, from),
                        _ => false,
                    }
            })
            .collect()
    }

    /// One fixed `zfs set` or `zfs inherit`; only a reset uses `inherit -r`.
    pub fn args(&self) -> Vec<String> {
        let name = self.setting.name();
        if self.recursive {
            return vec![
                "inherit".into(),
                "-r".into(),
                "--".into(),
                name.into(),
                self.dataset.clone(),
            ];
        }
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

fn child_source(parent: &str, source: &Source) -> Source {
    match source {
        Source::Local => Source::Inherited(parent.to_owned()),
        other => other.clone(),
    }
}

/// The default on the supported Debian guest when `-b` is omitted.
pub const DEFAULT_VOLBLOCKSIZE: u64 = 16 << 10;

/// Size and block size of a new volume, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    pub size: u64,
    pub block_size: Option<u64>,
}

/// `zfs create` of a filesystem or volume directly below a filesystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Create {
    pub parent: Target,
    pub name: String,
    pub volume: Option<Volume>,
    /// Explicit values by property; inherited values are never copied here.
    pub properties: Vec<(Setting, String)>,
    /// Effective values and sources to recheck, never command arguments.
    pub inherited: Vec<(Setting, String, Source)>,
}

impl Setting {
    /// Whether a filesystem (`false`) or volume (`true`) has this property.
    pub fn applies(self, volume: bool) -> bool {
        !volume || matches!(self, Self::Compression | Self::Reservation)
    }
}

impl Create {
    /// Valid names, a direct child, canonical values that apply to the type, nothing else.
    pub fn well_formed(&self) -> bool {
        let volume = self.volume.is_some();
        let sizes = self.volume.is_none_or(|v| {
            let block = v.block_size.unwrap_or(DEFAULT_VOLBLOCKSIZE);
            block.is_power_of_two()
                && (512..=LARGE_BLOCK).contains(&block)
                && v.size > 0
                && v.size.is_multiple_of(block)
        });
        valid_name(&self.parent.name)
            && valid_name(&self.name)
            && self
                .name
                .rsplit_once('/')
                .is_some_and(|(parent, last)| parent == self.parent.name && valid_component(last))
            && sizes
            && self.properties.windows(2).all(|w| w[0].0 < w[1].0)
            && self.properties.iter().all(|(setting, value)| {
                setting.applies(volume)
                    && value != "none"
                    && setting.canonical(value).as_deref() == Some(value.as_str())
            })
    }

    /// What a child would inherit after applying the explicit overrides.
    pub fn inheritance(&self, parent: &Settable) -> Option<Vec<(Setting, String, Source)>> {
        if parent.guid.to_string() != self.parent.guid {
            return None;
        }
        SETTINGS
            .into_iter()
            .filter(|s| s.inheritable() && s.applies(self.volume.is_some()))
            .filter(|s| !self.properties.iter().any(|(setting, _)| setting == s))
            .map(|s| {
                let p = parent.values.get(&s)?;
                let source = child_source(&self.parent.name, &p.source);
                matches!(source, Source::Inherited(_) | Source::Default)
                    .then(|| (s, p.value.clone(), source))
            })
            .collect()
    }

    /// Pool features the explicit values need.
    pub fn features(&self) -> Vec<&'static str> {
        self.properties
            .iter()
            .filter_map(|(setting, value)| setting.feature(value))
            .collect()
    }

    /// One `zfs create` with only the explicit values.
    pub fn args(&self) -> Vec<String> {
        let mut args = vec!["create".to_owned()];
        if let Some(v) = self.volume {
            args.extend(["-V".into(), v.size.to_string()]);
            if let Some(block) = v.block_size {
                args.extend(["-b".into(), block.to_string()]);
            }
        }
        for (setting, value) in &self.properties {
            args.extend(["-o".into(), format!("{}={value}", setting.name())]);
        }
        args.extend(["--".into(), self.name.clone()]);
        args
    }

    /// The new dataset exists with the planned type and reports each explicit value as local.
    pub fn verified(
        &self,
        listed: &BTreeMap<String, Dataset>,
        settable: &BTreeMap<String, Settable>,
    ) -> bool {
        use crate::dataset::DatasetKind;
        let kind_matches = match (listed.get(&self.name).map(|d| &d.kind), self.volume) {
            (Some(DatasetKind::Filesystem { .. }), None) => true,
            (Some(DatasetKind::Volume { size_bytes }), Some(v)) => size_bytes.value == v.size,
            _ => false,
        };
        kind_matches
            && settable.get(&self.name).is_some_and(|s| {
                s.guid == listed[&self.name].guid
                    && self.inherited.iter().all(|(setting, value, source)| {
                        s.values
                            .get(setting)
                            .is_some_and(|p| &p.value == value && &p.source == source)
                    })
                    && self.properties.iter().all(|(setting, value)| {
                        s.values.get(setting).is_some_and(|p| {
                            p.source == Source::Local && p.value == setting.native(value)
                        })
                    })
            })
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
