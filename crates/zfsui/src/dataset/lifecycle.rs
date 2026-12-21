//! Native state needed to check destructive operations independently of the dry run.

use super::{
    BTreeMap, Capture, DatasetName, ReadError, Record, SnapshotDependencies, decimal, decode,
    document, valid_name,
};

impl Record {
    pub(super) fn snapshot_dependencies(&self) -> Result<SnapshotDependencies, ReadError> {
        let mut clones: Vec<String> = match self.value("clones")? {
            "-" => Vec::new(),
            list => list.split(',').map(str::to_owned).collect(),
        };
        clones.sort();
        if clones.iter().any(|name| !valid_name(name)) || clones.windows(2).any(|w| w[0] == w[1]) {
            return Err(ReadError::InvalidOutput);
        }
        Ok(SnapshotDependencies {
            clones,
            holds: decimal(self.value("userrefs")?)?,
        })
    }

    fn txg(&self) -> Result<u64, ReadError> {
        decimal(self.createtxg.as_deref().ok_or(ReadError::InvalidOutput)?)
    }
}

pub(crate) struct SnapshotState {
    pub guid: u64,
    pub txg: u64,
    pub deps: SnapshotDependencies,
    pub deferred: bool,
}

/// Snapshot metadata for one dataset, a subtree, or one exact snapshot.
pub(crate) fn snapshot_state(
    capture: Capture<'_>,
    anchor: &str,
    recursive: bool,
) -> Result<BTreeMap<String, SnapshotState>, ReadError> {
    decode(capture, "zfs list", |record, guid| {
        let parent = record.snapshot_name()?.dataset();
        let valid = if anchor.contains('@') {
            record.name == anchor
        } else {
            parent.as_str() == anchor || recursive && parent.within(anchor)
        };
        if !valid {
            return Err(ReadError::InconsistentIdentity);
        }
        Ok(SnapshotState {
            guid,
            txg: record.txg()?,
            deps: record.snapshot_dependencies()?,
            deferred: match record.value("defer_destroy")? {
                "on" => true,
                "off" => false,
                _ => return Err(ReadError::InvalidOutput),
            },
        })
    })
}

pub(crate) fn bookmarks(
    capture: Capture<'_>,
    dataset: &str,
) -> Result<BTreeMap<String, u64>, ReadError> {
    document(capture, "zfs list")?
        .datasets
        .into_iter()
        .map(|(name, record)| {
            let (parent, component) = name
                .split_once('#')
                .ok_or(ReadError::InconsistentIdentity)?;
            if name != record.name
                || record.kind != "BOOKMARK"
                || parent != dataset
                || DatasetName::parse(parent).is_none()
                || parent.split('/').next() != Some(&record.pool)
                || name.len() > 255
                || component.is_empty()
                || !component
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.: ".contains(&b))
            {
                return Err(ReadError::InconsistentIdentity);
            }
            let txg = record.txg()?;
            if decimal(record.value("createtxg")?)? != txg {
                return Err(ReadError::InconsistentIdentity);
            }
            Ok((name, txg))
        })
        .collect()
}
