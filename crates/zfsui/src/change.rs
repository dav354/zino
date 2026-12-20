//! Dataset changes shared by `serve` and the helper (ADR 0023).
//!
//! Both sides derive the same targets from a filesystem and volume listing.
//! The helper recomputes them from its own root reading and refuses a plan
//! that disagrees. This module never executes commands.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::dataset::{Dataset, valid_name};

/// OpenZFS rejects longer names, including the snapshot component.
const MAX_NAME: usize = 255;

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
}
