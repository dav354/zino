//! Reviewed targets for destroy and rollback, derived from native state on both sides.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use serde::{Deserialize, Serialize};

use super::{Target, in_subtree};
use crate::dataset::{self, Dataset, DatasetName, SnapshotName};
use crate::query::{Query, Run};
use crate::zpool::{Capture, ReadError, decimal};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DestructiveAction {
    Dataset(String),
    Snapshots {
        name: String,
        recursive: bool,
    },
    /// Several snapshots of one dataset, written like ZFS does: `dataset@a,b`.
    Selection(String),
    Rollback(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Destructive {
    pub action: DestructiveAction,
    pub dataset: Target,
    pub snapshots: Vec<Target>,
    pub rollback_to: Option<Target>,
    pub reclaim: Option<u64>,
}

#[derive(Debug)]
pub enum Blocked {
    Invalid,
    Missing,
    Protected(Vec<String>),
    Read(&'static str, ReadError),
}

impl DestructiveAction {
    pub fn name(&self) -> &str {
        match self {
            Self::Dataset(name)
            | Self::Snapshots { name, .. }
            | Self::Selection(name)
            | Self::Rollback(name) => name,
        }
    }

    pub fn dataset(&self) -> Option<&str> {
        match self {
            Self::Dataset(name) => Some(DatasetName::parse(name)?.as_str()),
            Self::Selection(list) => {
                members(list)?;
                Some(list.split_once('@')?.0)
            }
            _ => Some(SnapshotName::parse(self.name())?.dataset().as_str()),
        }
    }

    /// Whether the live dataset stays as it is.
    pub fn only_snapshots(&self) -> bool {
        matches!(self, Self::Snapshots { .. } | Self::Selection(_))
    }

    fn tree(&self) -> bool {
        matches!(
            self,
            Self::Snapshots {
                recursive: true,
                ..
            }
        )
    }

    /// The name the operator types: a selection has no name of its own but its dataset's.
    pub fn confirm(&self) -> &str {
        match self {
            Self::Selection(_) => self.dataset().unwrap_or(self.name()),
            _ => self.name(),
        }
    }

    pub fn label(&self) -> String {
        if let Self::Selection(list) = self {
            let count = members(list).map_or(0, |names| names.len());
            return format!("destroy {count} snapshots of {}", self.confirm());
        }
        let verb = if matches!(self, Self::Rollback(_)) {
            "roll back to"
        } else {
            "destroy"
        };
        let suffix = if self.tree() {
            " and matching descendant snapshots"
        } else {
            ""
        };
        format!("{verb} {}{suffix}", self.name())
    }

    fn snapshot_query(&self, dataset: &str) -> Query {
        Query::SnapshotState {
            anchor: dataset.into(),
            recursive: self.tree(),
        }
    }

    pub async fn inspect<F: Future<Output = Run> + Send>(
        &self,
        read: impl Fn(Query) -> F,
        grant: &str,
    ) -> Result<Destructive, Blocked> {
        let name = self.dataset().ok_or(Blocked::Invalid)?;
        if !in_subtree(name, grant) {
            return Err(blocked(format!(
                "The target is outside the grant for {grant}."
            )));
        }
        if grant == name && !matches!(self, Self::Snapshots { .. } | Self::Selection(_)) {
            return Err(blocked(format!(
                "The grant root {grant} cannot be destroyed or rolled back."
            )));
        }
        let listed = read(Query::DatasetList).await;
        let listed = parsed("datasets", dataset::list(listed.capture()))?;
        let dataset = listed.get(name).ok_or(Blocked::Missing)?;
        let guid = dataset.guid;
        if matches!(self, Self::Dataset(_)) {
            let children: Vec<_> = listed
                .keys()
                .filter(|n| n.as_str() != name && in_subtree(n, name))
                .collect();
            if !children.is_empty() {
                return Err(blocked(format!(
                    "Child datasets prevent destruction: {}.",
                    children
                        .into_iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
        }

        let state = read(self.snapshot_query(name)).await;
        let state = parsed(
            "snapshot dependencies",
            dataset::snapshot_state(state.capture(), name, self.tree()),
        )?;
        let mut rollback_to = None;
        let affected: Vec<_> = match self {
            Self::Dataset(_) => state.iter().collect(),
            Self::Snapshots {
                name: full,
                recursive,
            } => {
                if !state.contains_key(full) {
                    return Err(Blocked::Missing);
                }
                let selected = SnapshotName::parse(full)
                    .ok_or(Blocked::Invalid)?
                    .component();
                state
                    .iter()
                    .filter(|(candidate, _)| {
                        candidate.as_str() == full
                            || *recursive
                                && SnapshotName::parse(candidate)
                                    .is_some_and(|s| s.component() == selected)
                    })
                    .collect()
            }
            Self::Selection(list) => {
                // The native command silently skips names that do not exist.
                let names = members(list).ok_or(Blocked::Invalid)?;
                if !names.iter().all(|name| state.contains_key(name)) {
                    return Err(Blocked::Missing);
                }
                state.iter().filter(|(n, _)| names.contains(*n)).collect()
            }
            Self::Rollback(full) => {
                let selected = state.get(full).ok_or(Blocked::Missing)?;
                rollback_to = Some(identity(full, selected.guid));
                let marks = read(Query::Bookmarks(name.into())).await;
                protect_bookmarks(marks.capture(), name, Some(selected.txg))?;
                state.iter().filter(|(_, s)| s.txg > selected.txg).collect()
            }
        };
        let mut blockers = Vec::new();
        for (full, s) in &affected {
            if s.deps.holds != 0 {
                blockers.push(format!("{full}: {} user hold(s)", s.deps.holds));
            }
            if !s.deps.clones.is_empty() {
                blockers.push(format!(
                    "{full}: dependent clones: {}",
                    s.deps.clones.join(", ")
                ));
            }
        }
        if !blockers.is_empty() {
            return Err(Blocked::Protected(blockers));
        }

        if matches!(self, Self::Dataset(_)) {
            // Removing the last clone of a deferred snapshot can also remove its origin.
            let origin = read(Query::Origin(name.into())).await;
            let origin = parsed(
                "dataset origin",
                dataset::origin(origin.capture(), name, guid),
            )?;
            if origin != "-" {
                SnapshotName::parse(&origin)
                    .ok_or(Blocked::Read("dataset origin", ReadError::InvalidOutput))?;
                let native = read(Query::SnapshotState {
                    anchor: origin.clone(),
                    recursive: false,
                })
                .await;
                let origin_state = parsed(
                    "clone origin",
                    dataset::snapshot_state(native.capture(), &origin, false),
                )?;
                let origin_state = origin_state.get(&origin).ok_or(Blocked::Read(
                    "clone origin",
                    ReadError::InconsistentIdentity,
                ))?;
                if origin_state.deferred || !origin_state.deps.clones.iter().any(|c| c == name) {
                    return Err(blocked(format!(
                        "The clone's origin {origin} is deferred for deletion or its dependencies could not be verified."
                    )));
                }
            }
        }
        let mut reclaim = None;
        if !matches!(self, Self::Rollback(_)) {
            let leaf = matches!(self, Self::Dataset(_));
            let native = read(Query::DestroyPreview {
                target: self.name().into(),
                recursive: self.tree() || leaf,
            })
            .await;
            let (mut targets, estimate) =
                parsed("native destroy dry run", dry_run(native.capture()))?;
            if leaf && !targets.remove(name)
                || !targets
                    .iter()
                    .copied()
                    .eq(affected.iter().map(|(name, _)| name.as_str()))
                || leaf == estimate.is_some()
            {
                return Err(Blocked::Read(
                    "native destroy dry run",
                    ReadError::InconsistentIdentity,
                ));
            }
            reclaim = estimate;
        }
        if matches!(self, Self::Dataset(_)) {
            let marks = read(Query::Bookmarks(name.into())).await;
            protect_bookmarks(marks.capture(), name, None)?;
        }
        Ok(Destructive {
            action: self.clone(),
            dataset: identity(name, guid),
            snapshots: affected
                .into_iter()
                .map(|(name, s)| identity(name, s.guid))
                .collect(),
            rollback_to,
            reclaim,
        })
    }
}

impl Destructive {
    pub fn well_formed(&self) -> bool {
        // The helper derives the entire result again before using any reviewed targets.
        self.action.dataset() == Some(&self.dataset.name)
    }

    pub fn args(&self) -> Vec<String> {
        let (op, recursive) = match &self.action {
            DestructiveAction::Dataset(_) => ("destroy", true),
            DestructiveAction::Selection(_) => ("destroy", false),
            DestructiveAction::Snapshots { recursive, .. } => ("destroy", *recursive),
            DestructiveAction::Rollback(_) => ("rollback", !self.snapshots.is_empty()),
        };
        let mut args = vec![op.into()];
        if recursive {
            args.push("-r".into());
        }
        args.extend(["--".into(), self.action.name().into()]);
        args
    }

    pub async fn verified<F: Future<Output = Run> + Send>(
        &self,
        read: impl Fn(Query) -> F,
    ) -> bool {
        let native = read(Query::DatasetList).await;
        let Ok(listed) = dataset::list(native.capture()) else {
            return false;
        };
        let name = &self.dataset.name;
        if matches!(self.action, DestructiveAction::Dataset(_)) {
            return !listed.keys().any(|candidate| in_subtree(candidate, name));
        }
        if !same(&listed, &self.dataset) {
            return false;
        }
        let native = read(self.action.snapshot_query(name)).await;
        let Ok(state) = dataset::snapshot_state(native.capture(), name, self.action.tree()) else {
            return false;
        };
        if self.snapshots.iter().any(|t| state.contains_key(&t.name)) {
            return false;
        }
        if let Some(target) = &self.rollback_to {
            return state.get(&target.name).is_some_and(|s| {
                target.guid == s.guid.to_string() && !state.values().any(|other| other.txg > s.txg)
            });
        }
        true
    }
}

/// The full names in `dataset@a,b`: at least two valid ones, each listed once.
fn members(list: &str) -> Option<BTreeSet<String>> {
    let (dataset, components) = list.split_once('@')?;
    let mut names = BTreeSet::new();
    for component in components.split(',') {
        let name = format!("{dataset}@{component}");
        SnapshotName::parse(&name)?;
        if !names.insert(name) {
            return None;
        }
    }
    (names.len() > 1).then_some(names)
}

fn identity(name: &str, guid: u64) -> Target {
    Target {
        name: name.into(),
        guid: guid.to_string(),
    }
}

fn same(listed: &BTreeMap<String, Dataset>, expected: &Target) -> bool {
    listed
        .get(&expected.name)
        .is_some_and(|d| d.guid.to_string() == expected.guid)
}

fn parsed<T>(reading: &'static str, result: Result<T, ReadError>) -> Result<T, Blocked> {
    result.map_err(|e| Blocked::Read(reading, e))
}

fn blocked(message: String) -> Blocked {
    Blocked::Protected(vec![message])
}

fn protect_bookmarks(
    capture: Capture<'_>,
    name: &str,
    rollback_txg: Option<u64>,
) -> Result<(), Blocked> {
    let marks = parsed("replication bookmarks", dataset::bookmarks(capture, name))?;
    let at_risk: Vec<_> = marks
        .into_iter()
        .filter(|(_, txg)| rollback_txg.is_none_or(|selected| *txg > selected))
        .map(|(name, _)| name)
        .collect();
    if at_risk.is_empty() {
        return Ok(());
    }
    Err(blocked(format!(
        "Would remove replication bookmarks: {}.",
        at_risk.join(", ")
    )))
}

fn dry_run(capture: Capture<'_>) -> Result<(BTreeSet<&str>, Option<u64>), ReadError> {
    let (stdout, stderr) = capture.complete()?;
    let text = std::str::from_utf8(stdout).map_err(|_| ReadError::InvalidOutput)?;
    if !stderr.is_empty() || !text.ends_with('\n') {
        return Err(ReadError::InvalidOutput);
    }
    let mut targets = BTreeSet::new();
    let mut estimate = None;
    for line in text.lines() {
        match line.split_once('\t') {
            Some(("destroy", target)) if estimate.is_none() && targets.insert(target) => (),
            Some(("reclaim", value)) if estimate.is_none() => estimate = Some(decimal(value)?),
            _ => return Err(ReadError::InvalidOutput),
        }
    }
    if targets.is_empty() {
        return Err(ReadError::InvalidOutput);
    }
    Ok((targets, estimate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_selection_names_several_snapshots_of_one_dataset() {
        let dataset = |list: &str| {
            let action = DestructiveAction::Selection(list.into());
            action.dataset().map(str::to_owned)
        };
        assert_eq!(dataset("tank/a@x,y"), Some("tank/a".into()));
        for bad in [
            "tank/a",
            "tank/a@x",
            "tank/a@x,x",
            "tank/a@x,",
            "tank/a@x,b@y",
            "tank/a@x%y",
            "-r@x,y",
            "@x,y",
        ] {
            assert_eq!(dataset(bad), None, "{bad}");
        }
        let action = DestructiveAction::Selection("tank/a@x,y".into());
        assert_eq!(action.label(), "destroy 2 snapshots of tank/a");
        assert_eq!(action.confirm(), "tank/a");
    }

    fn success(stdout: &str) -> Capture<'_> {
        Capture::Success {
            stdout: stdout.as_bytes(),
            stderr: b"",
        }
    }

    #[test]
    fn a_dry_run_ends_with_its_only_estimate() {
        let text = "destroy\ta@b\nreclaim\t1\n";
        assert!(dry_run(success(text)).is_ok());
        for more in ["reclaim\t2\n", "destroy\ta@c\n"] {
            assert!(dry_run(success(&format!("{text}{more}"))).is_err());
        }
    }

    proptest! {
        #[test]
        fn a_dry_run_reports_exactly_its_targets(
            targets in proptest::collection::btree_set("[a-z]{1,6}@[a-z]{1,6}", 1..6),
            reclaim in proptest::option::of(any::<u64>()),
        ) {
            let mut text: String = targets.iter().map(|t| format!("destroy\t{t}\n")).collect();
            let repeated = format!("{text}destroy\t{}\n", targets.first().unwrap());
            prop_assert!(dry_run(success(&repeated)).is_err());
            if let Some(bytes) = reclaim {
                text += &format!("reclaim\t{bytes}\n");
            }
            let (found, estimate) = dry_run(success(&text)).unwrap();
            prop_assert!(found.iter().copied().eq(targets.iter().map(String::as_str)));
            prop_assert_eq!(estimate, reclaim);
            prop_assert!(dry_run(success(text.trim_end())).is_err(), "cut off");
        }

        #[test]
        fn an_accepted_dry_run_has_no_unread_line(
            text in "((destroy|reclaim|warn)\t?[a-z0-9@]{0,5}\n?){0,6}",
        ) {
            if let Ok((found, estimate)) = dry_run(success(&text)) {
                prop_assert_eq!(found.len() + usize::from(estimate.is_some()), text.lines().count());
            }
        }
    }
}
