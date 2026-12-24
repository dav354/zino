//! Explicit values, inheritance and recursive resets.

use super::{LARGE_BLOCK, MAX_RECORDSIZE, USUAL_RECORDSIZE, in_subtree};
use crate::dataset::{Settable, Source, valid_name};
use crate::discovery::{Discovery, pool_flag};
use crate::format::size_bytes;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The properties a reviewed plan may change (design).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    Compression,
    Atime,
    Recordsize,
    Sync,
    Quota,
    Reservation,
    #[serde(rename = "defaultuserquota")]
    DefaultUserQuota,
    #[serde(rename = "defaultgroupquota")]
    DefaultGroupQuota,
}

/// What every supported OpenZFS has, also for a new dataset.
pub const SETTINGS: [Setting; 6] = [
    Setting::Compression,
    Setting::Atime,
    Setting::Recordsize,
    Setting::Sync,
    Setting::Quota,
    Setting::Reservation,
];

/// What OpenZFS has since 2.4, for filesystems only.
pub const DEFAULT_QUOTAS: [Setting; 2] = [Setting::DefaultUserQuota, Setting::DefaultGroupQuota];

pub fn all_settings() -> impl Iterator<Item = Setting> {
    SETTINGS.into_iter().chain(DEFAULT_QUOTAS)
}

impl Setting {
    pub fn name(self) -> &'static str {
        match self {
            Self::Compression => "compression",
            Self::Atime => "atime",
            Self::Recordsize => "recordsize",
            Self::Sync => "sync",
            Self::Quota => "quota",
            Self::Reservation => "reservation",
            Self::DefaultUserQuota => "defaultuserquota",
            Self::DefaultGroupQuota => "defaultgroupquota",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        all_settings().find(|s| s.name() == name)
    }

    /// Whether a filesystem (`false`) or volume (`true`) has this property.
    pub fn applies(self, volume: bool) -> bool {
        !volume || matches!(self, Self::Compression | Self::Sync | Self::Reservation)
    }

    /// Limits and guarantees are cleared with `none`, never inherited.
    pub fn inheritable(self) -> bool {
        !matches!(self, Self::Quota | Self::Reservation) && !self.sourceless()
    }

    /// OpenZFS reports no source for default quotas; only a value other than 0 was set.
    pub fn sourceless(self) -> bool {
        DEFAULT_QUOTAS.contains(&self)
    }

    /// The canonical form of an accepted value, or `None`. Sizes become decimal bytes.
    pub fn canonical(self, input: &str) -> Option<String> {
        let size = size_bytes(input).filter(|n| *n > 0);
        match self {
            Self::Compression => {
                matches!(input, "off" | "on" | "lz4" | "zstd").then(|| input.to_owned())
            }
            Self::Atime => matches!(input, "on" | "off").then(|| input.to_owned()),
            Self::Sync => {
                matches!(input, "standard" | "always" | "disabled").then(|| input.to_owned())
            }
            Self::Recordsize => size
                .filter(|n| n.is_power_of_two() && (512..=MAX_RECORDSIZE).contains(n))
                .map(|n| n.to_string()),
            _ if input == "none" => Some(input.to_owned()),
            _ => size.map(|n| n.to_string()),
        }
    }

    /// How OpenZFS reports an accepted value with `-p`.
    pub fn native(self, value: &str) -> String {
        match (self, value) {
            (limit, "none") if !limit.inheritable() => "0".into(),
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

/// The largest record size that this host and the pool of `dataset` allow.
pub fn largest_recordsize(found: &Discovery, dataset: &str) -> u64 {
    let host = found.max_recordsize.unwrap_or(USUAL_RECORDSIZE);
    let features = found.features.as_ref().ok();
    let large = features.and_then(|all| pool_flag(all, dataset, "feature@large_blocks"));
    match large {
        Some("enabled" | "active") | None => host.min(MAX_RECORDSIZE),
        Some(_) => LARGE_BLOCK,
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

/// Only inheritance can be recursive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyAction {
    Set(String),
    Inherit,
    Reset,
}

impl PropertyAction {
    pub fn value(&self) -> Option<&str> {
        match self {
            Self::Set(v) => Some(v),
            Self::Inherit | Self::Reset => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "WireProperty", into = "WireProperty")]
pub struct PropertyChange {
    pub dataset: String,
    pub setting: Setting,
    pub action: PropertyAction,
    /// Ancestors, the dataset and its descendants that have the property, by name.
    pub rows: Vec<Row>,
}

/// Keep the version 2 fields and reject contradictory actions at decode time.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireProperty {
    dataset: String,
    setting: Setting,
    value: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    recursive: bool,
    rows: Vec<Row>,
}

impl TryFrom<WireProperty> for PropertyChange {
    type Error = &'static str;

    fn try_from(wire: WireProperty) -> Result<Self, Self::Error> {
        let action = match (wire.value, wire.recursive) {
            (Some(value), false) => PropertyAction::Set(value),
            (None, false) => PropertyAction::Inherit,
            (None, true) => PropertyAction::Reset,
            (Some(_), true) => return Err("a reset cannot set a value"),
        };
        Ok(Self {
            dataset: wire.dataset,
            setting: wire.setting,
            action,
            rows: wire.rows,
        })
    }
}

impl From<PropertyChange> for WireProperty {
    fn from(plan: PropertyChange) -> Self {
        let (value, recursive) = match plan.action {
            PropertyAction::Set(v) => (Some(v), false),
            PropertyAction::Inherit => (None, false),
            PropertyAction::Reset => (None, true),
        };
        Self {
            dataset: plan.dataset,
            setting: plan.setting,
            value,
            recursive,
            rows: plan.rows,
        }
    }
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
        action: PropertyAction,
    ) -> Option<Self> {
        let plan = Self {
            dataset: dataset.to_owned(),
            setting,
            action,
            rows: property_rows(settable, dataset, setting)?,
        };
        plan.well_formed().then_some(plan)
    }

    /// The dataset and its descendants.
    pub fn subtree(&self) -> impl Iterator<Item = &Row> {
        self.rows
            .iter()
            .filter(|r| in_subtree(&r.name, &self.dataset))
    }

    /// Valid names and values, sorted rows related to the dataset, nothing else.
    pub fn well_formed(&self) -> bool {
        let value = match &self.action {
            PropertyAction::Inherit | PropertyAction::Reset => self.setting.inheritable(),
            PropertyAction::Set(v) => self.setting.canonical(v).as_deref() == Some(v.as_str()),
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
        match &self.action {
            PropertyAction::Set(v) => {
                // An unset limit and a cleared one are the same to the operator.
                (self.setting.inheritable() && target.source != Source::Local)
                    || target.value != self.setting.native(v)
            }
            PropertyAction::Reset => self.subtree().any(|r| r.source == Source::Local),
            PropertyAction::Inherit => target.source == Source::Local,
        }
    }

    /// A pool root has no parent from which to read the default value.
    pub fn expected(&self) -> (Option<String>, Source) {
        match &self.action {
            PropertyAction::Set(v) if self.setting.sourceless() && v == "none" => {
                (Some("0".into()), Source::Default)
            }
            PropertyAction::Set(v) => (Some(self.setting.native(v)), Source::Local),
            PropertyAction::Inherit | PropertyAction::Reset => self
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
            && (self.action != PropertyAction::Reset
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
                self.action == PropertyAction::Reset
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
        let mut args = match &self.action {
            PropertyAction::Set(v) => vec!["set".into(), "--".into(), format!("{name}={v}")],
            PropertyAction::Inherit => vec!["inherit".into(), "--".into(), name.into()],
            PropertyAction::Reset => vec!["inherit".into(), "-r".into(), "--".into(), name.into()],
        };
        args.push(self.dataset.clone());
        args
    }
}

pub(super) fn child_source(parent: &str, source: &Source) -> Source {
    match source {
        Source::Local => Source::Inherited(parent.to_owned()),
        other => other.clone(),
    }
}
