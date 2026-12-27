//! Dataset changes shared by `serve` and the helper (ADR 0023).
//!
//! Both sides derive the same targets from a filesystem and volume listing.
//! The helper recomputes them from its own root reading and refuses a plan
//! that disagrees. This module never executes commands.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::dataset::{Dataset, valid_name};

mod clone;
mod create;
mod destructive;
mod directory;
mod files;
mod keys;
mod mountpoint;
mod property;
#[cfg(test)]
mod tests;

pub use clone::CloneBlocked;
pub use clone::CloneSnapshot;
pub use create::{Create, DEFAULT_VOLBLOCKSIZE, Volume};
pub use destructive::Blocked as DestructiveBlocked;
pub use destructive::{Destructive, DestructiveAction};
pub use directory::{Directory, Owner};
pub use files::{FileAction, FileWork, Job, JobResult, JobStep};
pub use files::{
    FilesBlocked, PHYSICAL_REWRITE, PlannedFiles, can_rewrite, keeps_birth_times, rewrite_args,
    rsync_args,
};
pub use keys::{ENCRYPTION_FEATURE, KeyMember, KeyMount, Unmounted};
pub use keys::{KeyAction, KeyPlan, KeyState, Passphrase};
pub use mountpoint::{
    MountBlocked, MountpointChange, Move, check_free, check_path, inherited_path, mountpoint_args,
};
pub use property::{
    DEFAULT_QUOTAS, PropertyAction, PropertyChange, Row, SETTINGS, Setting, all_settings,
    largest_recordsize, property_rows,
};

/// OpenZFS rejects longer names, including the snapshot component.
const MAX_NAME: usize = 255;
/// Record sizes above this need the `large_blocks` pool feature.
const LARGE_BLOCK: u64 = 128 << 10;
/// The largest record size of OpenZFS. A host can allow less.
const MAX_RECORDSIZE: u64 = 16 << 20;
/// What every OpenZFS allows, for a host whose limit is unreadable.
const USUAL_RECORDSIZE: u64 = 1 << 20;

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
