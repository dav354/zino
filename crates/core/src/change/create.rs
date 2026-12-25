//! Creation below a granted filesystem.

use super::{
    LARGE_BLOCK, SETTINGS, Setting, Target, mountpoint::check_path, property::child_source,
    valid_component,
};
use crate::dataset::{Dataset, Settable, Source, valid_name};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub encrypted: bool,
    /// A path of its own instead of the inherited one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mountpoint: Option<String>,
    /// Explicit values by property; inherited values are never copied here.
    pub properties: Vec<(Setting, String)>,
    /// Effective values and sources to recheck, never command arguments.
    pub inherited: Vec<(Setting, String, Source)>,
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
            && (!self.encrypted || !volume)
            && self
                .mountpoint
                .as_deref()
                .is_none_or(|path| !volume && check_path(path).is_ok())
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
            .chain(self.encrypted.then_some(super::ENCRYPTION_FEATURE))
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
        if self.encrypted {
            for option in ["encryption=on"]
                .into_iter()
                .chain(super::keys::KEY_PROPERTIES.iter().copied())
            {
                args.extend(["-o".into(), option.into()]);
            }
        }
        if let Some(path) = &self.mountpoint {
            args.extend(["-o".into(), format!("mountpoint={path}")]);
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
            (
                Some(DatasetKind::Filesystem {
                    mounted,
                    mountpoint,
                }),
                None,
            ) => self.mountpoint.as_ref().is_none_or(|path| {
                *mounted && mountpoint.value == *path && mountpoint.source == Source::Local
            }),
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
