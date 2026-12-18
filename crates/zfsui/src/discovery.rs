//! Independent, unprivileged observations of the OpenZFS CLI (ADR 0003).

use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use serde::Deserialize;

use crate::PoolSummary;
use crate::host::{DATASET_COLUMNS, DATASET_PROPERTIES, Query, Runner};
use crate::zpool::{
    Capture, Object, Property, ReadError, Version, decimal, decode, parse_pools, unique_objects,
};

type Identities = BTreeMap<String, u64>;

#[derive(Debug)]
pub struct Discovery {
    pub observed_at: SystemTime,
    pub versions: Versions,
    pub pools: Result<Vec<PoolSummary>, ReadError>,
    pub status: Result<Identities, ReadError>,
    pub features: Result<BTreeMap<u64, PoolFeatures>, ReadError>,
    pub datasets: Result<Identities, ReadError>,
    pub properties: Result<Identities, ReadError>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PoolFeatures {
    pub name: String,
    pub compatibility: Option<String>,
    pub readonly: Option<String>,
    pub flags: BTreeMap<String, String>,
}

#[derive(Debug)]
pub struct Versions {
    pub userland: Result<String, ReadError>,
    pub module: Result<String, ReadError>,
}

impl Versions {
    pub fn mismatch(&self) -> Option<bool> {
        let tools = self.userland.as_ref().ok()?.strip_prefix("zfs-")?;
        let module = self.module.as_ref().ok()?.strip_prefix("zfs-kmod-")?;
        Some(tools != module)
    }
}

/// Run each query once. A failed probe must not hide independent evidence.
pub async fn discover(runner: &impl Runner) -> Discovery {
    let observed_at = SystemTime::now();
    let versions = versions(runner.run(Query::Version).await.capture());
    let list = runner.run(Query::PoolList).await;
    let status = runner.run(Query::PoolStatus).await;
    let pools = parse_pools(list.capture(), Some(status.capture()));
    let listed = pools.as_deref().ok();
    let status = pool_status(status.capture(), listed);
    let features = pool_features(runner.run(Query::PoolFeatures).await.capture(), listed);
    let datasets = dataset_ids(runner.run(Query::DatasetList).await.capture(), "zfs list");
    let properties = dataset_ids(
        runner.run(Query::DatasetProperties).await.capture(),
        "zfs get",
    )
    .and_then(|ids| {
        if datasets.as_ref().is_ok_and(|list| list != &ids) {
            return Err(ReadError::InconsistentIdentity);
        }
        Ok(ids)
    });
    Discovery {
        observed_at,
        versions,
        pools,
        status,
        features,
        datasets,
        properties,
    }
}

fn versions(capture: Capture<'_>) -> Versions {
    let output = capture
        .complete()
        .and_then(|(stdout, _)| std::str::from_utf8(stdout).map_err(|_| ReadError::InvalidOutput));
    let read = |prefix: &str| {
        let mut lines = output?.lines().filter(|line| {
            line.starts_with(prefix) && (prefix != "zfs-" || !line.starts_with("zfs-kmod-"))
        });
        let line = lines.next().ok_or(ReadError::Unavailable)?;
        let version = &line[prefix.len()..];
        if lines.next().is_some()
            || !version.starts_with(|c: char| c.is_ascii_digit())
            || !version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_+~:".contains(&b))
        {
            return Err(ReadError::InvalidOutput);
        }
        Ok(line.to_owned())
    };
    Versions {
        userland: read("zfs-"),
        module: read("zfs-kmod-"),
    }
}

#[derive(Deserialize)]
struct Status {
    name: String,
    pool_guid: String,
    state: String,
    #[serde(deserialize_with = "unique_objects")]
    vdevs: BTreeMap<String, Root>,
}

#[derive(Deserialize)]
struct Root {
    guid: String,
}

fn pool_status(
    capture: Capture<'_>,
    listed: Option<&[PoolSummary]>,
) -> Result<Identities, ReadError> {
    let (stdout, stderr) = capture.complete()?;
    if !stderr.is_empty() {
        return Err(ReadError::InvalidOutput);
    }
    let mut ids = Identities::new();
    let mut guids = BTreeSet::new();
    for (name, status) in decode::<Status>(stdout, "zpool status")? {
        if name != status.name
            || name.is_empty()
            || status
                .vdevs
                .get(&name)
                .is_none_or(|root| root.guid != status.pool_guid)
        {
            return Err(ReadError::InconsistentIdentity);
        }
        if status.state.is_empty() {
            return Err(ReadError::InvalidOutput);
        }
        let guid = decimal(&status.pool_guid)?;
        if !guids.insert(guid) {
            return Err(ReadError::InconsistentIdentity);
        }
        ids.insert(name, guid);
    }
    if let Some(list) = listed
        && (list.len() != ids.len() || list.iter().any(|p| ids.get(&p.name) != Some(&p.guid)))
    {
        return Err(ReadError::InconsistentIdentity);
    }
    Ok(ids)
}

#[derive(Deserialize)]
struct Features {
    name: String,
    pool_guid: String,
    #[serde(deserialize_with = "unique_objects")]
    properties: BTreeMap<String, Property>,
}

fn pool_features(
    capture: Capture<'_>,
    listed: Option<&[PoolSummary]>,
) -> Result<BTreeMap<u64, PoolFeatures>, ReadError> {
    let (stdout, stderr) = capture.complete()?;
    if !stderr.is_empty() {
        return Err(ReadError::InvalidOutput);
    }
    let mut pools = BTreeMap::new();
    for (name, pool) in decode::<Features>(stdout, "zpool get")? {
        let mut props = pool.properties;
        let guid = decimal(&pool.pool_guid)?;
        if name.is_empty()
            || name != pool.name
            || guid != property_guid(&props)?
            || pools.contains_key(&guid)
        {
            return Err(ReadError::InconsistentIdentity);
        }
        let compatibility = props.remove("compatibility").map(|p| p.value);
        let readonly = props.remove("readonly").map(|p| p.value);
        let flags = props
            .into_iter()
            .filter(|(key, _)| key.starts_with("feature@") || key.starts_with("unsupported@"))
            .map(|(key, property)| (key, property.value))
            .collect();
        pools.insert(
            guid,
            PoolFeatures {
                name,
                compatibility,
                readonly,
                flags,
            },
        );
    }
    if let Some(list) = listed
        && (list.len() != pools.len()
            || list
                .iter()
                .any(|p| pools.get(&p.guid).is_none_or(|f| f.name != p.name)))
    {
        return Err(ReadError::InconsistentIdentity);
    }
    Ok(pools)
}

fn property_guid(props: &BTreeMap<String, Property>) -> Result<u64, ReadError> {
    decimal(&props.get("guid").ok_or(ReadError::InvalidOutput)?.value)
}

#[derive(Deserialize)]
struct DatasetDocument {
    output_version: Object<Version>,
    #[serde(deserialize_with = "unique_objects")]
    datasets: BTreeMap<String, Dataset>,
}

#[derive(Deserialize)]
struct Dataset {
    name: String,
    pool: String,
    #[serde(deserialize_with = "unique_objects")]
    properties: BTreeMap<String, Property>,
}

fn dataset_ids(capture: Capture<'_>, command: &str) -> Result<Identities, ReadError> {
    let (stdout, stderr) = capture.complete()?;
    let Object(doc) = serde_json::from_slice::<Object<DatasetDocument>>(stdout)
        .map_err(|_| ReadError::InvalidOutput)?;
    doc.output_version.0.check(command)?;
    if !stderr.is_empty()
        && !(command == "zfs list"
            && doc.datasets.is_empty()
            && stderr == b"no datasets available\n")
    {
        return Err(ReadError::InvalidOutput);
    }
    let fields = if command == "zfs list" {
        DATASET_COLUMNS
    } else {
        DATASET_PROPERTIES
    };
    let mut ids = Identities::new();
    let mut guids = BTreeSet::new();
    for (name, dataset) in doc.datasets {
        if fields
            .split(',')
            .any(|key| key != "name" && !dataset.properties.contains_key(key))
        {
            return Err(ReadError::InvalidOutput);
        }
        let guid = property_guid(&dataset.properties)?;
        if name.is_empty()
            || name != dataset.name
            || name.split('/').next() != Some(&dataset.pool)
            || !guids.insert(guid)
        {
            return Err(ReadError::InconsistentIdentity);
        }
        ids.insert(name, guid);
    }
    Ok(ids)
}
