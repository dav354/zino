//! Clone identities shared by the preview and the helper.

use std::collections::BTreeMap;
use std::future::Future;

use serde::{Deserialize, Serialize};

use super::Target;
use crate::dataset::{self, Dataset, DatasetKind, SnapshotName};
use crate::query::{Query, Run};
use crate::zpool::ReadError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloneSnapshot {
    pub source: Target,
    pub snapshot: Target,
    pub parent: Target,
    pub name: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CloneBlocked {
    Invalid,
    MissingSource,
    MissingParent,
    ParentVolume,
    Occupied,
    Read(&'static str, ReadError),
}

fn names<'a>(snapshot: &'a str, name: &'a str) -> Option<(&'a str, &'a str)> {
    let source = SnapshotName::parse(snapshot)?.dataset().as_str();
    let (parent, child) = name.rsplit_once('/')?;
    (dataset::valid_name(name)
        && super::valid_component(child)
        && source.split('/').next() == parent.split('/').next())
    .then_some((source, parent))
}

fn target(name: &str, dataset: &Dataset) -> Target {
    Target {
        name: name.into(),
        guid: dataset.guid.to_string(),
    }
}

impl CloneSnapshot {
    pub(crate) fn well_formed(&self) -> bool {
        names(&self.snapshot.name, &self.name) == Some((&self.source.name, &self.parent.name))
    }

    pub(crate) async fn inspect<F: Future<Output = Run> + Send>(
        read: impl Fn(Query) -> F,
        snapshot: &str,
        name: &str,
    ) -> Result<Self, CloneBlocked> {
        use CloneBlocked::*;
        let (source, parent) = names(snapshot, name).ok_or(Invalid)?;
        let listed = dataset::list(read(Query::DatasetList).await.capture())
            .map_err(|e| Read("datasets", e))?;
        let source_id = target(source, listed.get(source).ok_or(MissingSource)?);
        let parent_dataset = listed.get(parent).ok_or(MissingParent)?;
        if !matches!(parent_dataset.kind, DatasetKind::Filesystem { .. }) {
            return Err(ParentVolume);
        }
        if listed.contains_key(name) {
            return Err(Occupied);
        }
        let snapshots = dataset::snapshot_guids(
            read(Query::Snapshots(source.into())).await.capture(),
            source,
        )
        .map_err(|e| Read("snapshots", e))?;
        let guid = snapshots.get(snapshot).ok_or(MissingSource)?;
        Ok(Self {
            source: source_id,
            snapshot: Target {
                name: snapshot.into(),
                guid: guid.to_string(),
            },
            parent: target(parent, parent_dataset),
            name: name.into(),
        })
    }

    pub(crate) fn args(&self) -> Vec<String> {
        vec![
            "clone".into(),
            "--".into(),
            self.snapshot.name.clone(),
            self.name.clone(),
        ]
    }

    pub(crate) async fn verified<F: Future<Output = Run> + Send>(
        &self,
        read: impl Fn(Query) -> F,
    ) -> bool {
        let Ok(listed) = dataset::list(read(Query::DatasetList).await.capture()) else {
            return false;
        };
        let Some(clone) = listed.get(&self.name) else {
            return false;
        };
        if !same(&listed, &self.source) || !same(&listed, &self.parent) {
            return false;
        }
        let Some(source) = listed.get(&self.source.name) else {
            return false;
        };
        if std::mem::discriminant(&source.kind) != std::mem::discriminant(&clone.kind) {
            return false;
        }
        let origin = read(Query::Origin(self.name.clone())).await;
        if dataset::origin(origin.capture(), &self.name, clone.guid).as_deref()
            != Ok(self.snapshot.name.as_str())
        {
            return false;
        }
        let snapshots = read(Query::Snapshots(self.source.name.clone())).await;
        dataset::snapshot_guids(snapshots.capture(), &self.source.name).is_ok_and(|snapshots| {
            snapshots
                .get(&self.snapshot.name)
                .is_some_and(|guid| guid.to_string() == self.snapshot.guid)
        })
    }
}

fn same(listed: &BTreeMap<String, Dataset>, expected: &Target) -> bool {
    listed
        .get(&expected.name)
        .is_some_and(|d| d.guid.to_string() == expected.guid)
}
