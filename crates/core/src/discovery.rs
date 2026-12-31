//! Independent, unprivileged observations of the OpenZFS CLI (ADR 0003).

use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use futures_util::future::{join, join3};
use serde::{Deserialize, Serialize};

use crate::dataset::{self, Dataset, DatasetProperties};
use crate::query::{Query, Runner};
use crate::share::Servers;
use crate::zpool::{
    Beside, Capture, Object, PoolSummary, Property, ReadError, Version, decimal, decode,
    decode_status, parse_pools, unique_objects,
};

#[derive(Debug)]
pub struct Discovery {
    pub observed_at: SystemTime,
    pub versions: Versions,
    pub pools: Result<Vec<PoolSummary>, ReadError>,
    pub status: Result<Topology, ReadError>,
    pub features: Result<BTreeMap<u64, PoolFeatures>, ReadError>,
    pub datasets: Result<BTreeMap<String, Dataset>, ReadError>,
    pub properties: Result<BTreeMap<String, DatasetProperties>, ReadError>,
    /// Whether there is anything to say about shares.
    pub servers: Servers,
    /// What the module allows, if it says so.
    pub max_recordsize: Option<u64>,
    /// Last successful reading of each section that failed this time.
    pub stale: Sections,
}

/// One retained value per section, never written to disk (ADR 0002).
#[derive(Debug, Clone, Default)]
pub struct Sections {
    pub userland: Option<Kept<String>>,
    pub module: Option<Kept<String>>,
    pub pools: Option<Kept<Vec<PoolSummary>>>,
    pub status: Option<Kept<Topology>>,
    pub features: Option<Kept<BTreeMap<u64, PoolFeatures>>>,
    pub datasets: Option<Kept<BTreeMap<String, Dataset>>>,
    pub properties: Option<Kept<BTreeMap<String, DatasetProperties>>>,
}

#[derive(Debug, Clone)]
pub struct Kept<T> {
    pub observed_at: SystemTime,
    pub data: T,
}

/// The live explorer's memory of the last successful reading per section.
#[derive(Debug, Default)]
pub struct Memory(Sections);

impl Memory {
    /// Remember fresh sections and attach the retained copy to failed ones.
    pub fn retain(&mut self, found: &mut Discovery) {
        let at = found.observed_at;
        let (kept, stale) = (&mut self.0, &mut found.stale);
        keep(
            &mut kept.userland,
            &found.versions.userland,
            &mut stale.userland,
            at,
        );
        keep(
            &mut kept.module,
            &found.versions.module,
            &mut stale.module,
            at,
        );
        keep(&mut kept.pools, &found.pools, &mut stale.pools, at);
        keep(&mut kept.status, &found.status, &mut stale.status, at);
        keep(&mut kept.features, &found.features, &mut stale.features, at);
        keep(&mut kept.datasets, &found.datasets, &mut stale.datasets, at);
        keep(
            &mut kept.properties,
            &found.properties,
            &mut stale.properties,
            at,
        );
    }

    /// The pool summary alone shares the inventory's retained pool list.
    pub fn retain_pools(
        &mut self,
        pools: &Result<Vec<PoolSummary>, ReadError>,
        at: SystemTime,
    ) -> Option<Kept<Vec<PoolSummary>>> {
        let mut stale = None;
        keep(&mut self.0.pools, pools, &mut stale, at);
        stale
    }
}

fn keep<T: Clone>(
    kept: &mut Option<Kept<T>>,
    current: &Result<T, ReadError>,
    stale: &mut Option<Kept<T>>,
    observed_at: SystemTime,
) {
    match current {
        Ok(data) => {
            *kept = Some(Kept {
                observed_at,
                data: data.clone(),
            })
        }
        Err(_) => *stale = kept.clone(),
    }
}

/// The root VDEV of every readable pool. Serializes as that map alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Topology {
    pub pools: BTreeMap<String, Vdev>,
    /// Pools whose own status could not be read or did not match the listing.
    #[serde(skip)]
    pub errors: BTreeMap<String, ReadError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PoolFeatures {
    pub name: String,
    pub compatibility: Option<String>,
    pub readonly: Option<String>,
    pub flags: BTreeMap<String, String>,
    #[serde(skip)]
    pub health: String,
    #[serde(skip)]
    pub bootfs: Option<String>,
    #[serde(skip)]
    pub checkpoint: bool,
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

/// Run each query once, all together: one that hangs must not hold up the others. A failed probe
/// must not hide independent evidence.
pub async fn discover(runner: &impl Runner) -> Discovery {
    let observed_at = SystemTime::now();
    let pools = join3(
        runner.run(Query::PoolList),
        runner.run(Query::PoolStatus),
        runner.run(Query::PoolFeatures),
    );
    let datasets = join(
        runner.run(Query::DatasetList),
        runner.run(Query::DatasetProperties),
    );
    let (version, (list, status, features), (names, properties)) =
        join3(runner.run(Query::Version), pools, datasets).await;
    let versions = versions(version.capture());
    let pools = parse_pools(list.capture(), Some(status.capture()));
    let listed = pools.as_deref().ok();
    let status = pool_status(status.capture(), listed);
    let features = pool_features(features.capture(), listed);
    let datasets = dataset::list(names.capture());
    let properties = dataset::properties(properties.capture(), datasets.as_ref().ok());
    Discovery {
        observed_at,
        versions,
        pools,
        status,
        features,
        datasets,
        properties,
        servers: runner.servers(),
        max_recordsize: runner.max_recordsize(),
        stale: Sections::default(),
    }
}

/// The state of `feature` on the pool of `dataset`, if both are listed.
pub fn pool_flag<'a>(
    features: &'a BTreeMap<u64, PoolFeatures>,
    dataset: &str,
    feature: &str,
) -> Option<&'a str> {
    let pool = dataset.split('/').next();
    let mut pools = features.values();
    let found = pools.find(|features| Some(features.name.as_str()) == pool)?;
    found.flags.get(feature).map(String::as_str)
}

#[derive(Deserialize)]
struct VersionDocument {
    output_version: Object<Version>,
    zfs_version: Object<Installed>,
}

#[derive(Deserialize)]
struct Installed {
    userland: String,
    kernel: String,
}

pub fn versions(capture: Capture<'_>) -> Versions {
    let installed = capture.complete().and_then(|(stdout, _)| {
        let Object(document) = serde_json::from_slice::<Object<VersionDocument>>(stdout)
            .map_err(|_| ReadError::InvalidOutput)?;
        document.output_version.0.check("zfs version")?;
        Ok(document.zfs_version.0)
    });
    let checked = |part: fn(&Installed) -> &str, prefix: &str| {
        let version = part(installed.as_ref().map_err(|e| *e)?);
        version
            .strip_prefix(prefix)
            .filter(|number| number.starts_with(|c: char| c.is_ascii_digit()))
            .filter(|number| {
                number
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_+~:".contains(&b))
            })
            .map(|_| version.to_owned())
            .ok_or(ReadError::InvalidOutput)
    };
    Versions {
        userland: checked(|i| &i.userland, "zfs-"),
        module: checked(|i| &i.kernel, "zfs-kmod-"),
    }
}

#[derive(Deserialize)]
struct Status {
    name: String,
    pool_guid: String,
    state: String,
    #[serde(deserialize_with = "unique_objects")]
    vdevs: BTreeMap<String, Vdev>,
    /// Read again and checked as a task; here it only says whether a resilver runs.
    #[serde(default)]
    scan_stats: serde_json::Value,
    #[serde(flatten)]
    beside: Beside<Vdev>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Serialize)]
pub struct Vdev {
    pub name: String,
    #[serde(
        deserialize_with = "vdev_guid",
        serialize_with = "crate::format::decimal_string"
    )]
    pub guid: u64,
    pub vdev_type: String,
    pub state: String,
    /// `normal`, or what the device does for the others: `special`, `dedup`, `log`,
    /// `l2cache` or `spare`.
    #[serde(default)]
    pub class: String,
    /// The device node or file of a leaf.
    pub path: Option<String>,
    // Counts as `zpool status` abbreviates them, such as `1.2K`; spares have none.
    pub read_errors: Option<String>,
    pub write_errors: Option<String>,
    pub checksum_errors: Option<String>,
    /// Bytes a scrub or resilver wrote to this disk. The number stays when it ends.
    #[serde(default, skip_serializing)]
    scan_processed: Option<String>,
    /// The disk waits for the resilver after the current one.
    #[serde(default, skip_serializing)]
    resilver_deferred: Option<String>,
    /// A disk that does not hold all its data yet.
    #[serde(skip)]
    pub behind: bool,
    /// On the root: whether a resilver or rebuild runs.
    #[serde(skip)]
    pub resilvering: bool,
    #[serde(default, deserialize_with = "unique_objects")]
    pub vdevs: BTreeMap<String, Vdev>,
}

impl Vdev {
    /// The device node, if it surely still belongs to this device. Another disk may have
    /// taken the name of one that is gone.
    pub fn open_path(&self) -> Option<&str> {
        let open = matches!(
            self.state.as_str(),
            "ONLINE" | "DEGRADED" | "AVAIL" | "INUSE"
        );
        self.path.as_deref().filter(|_| open)
    }

    /// The GUIDs of the disks below this device that ZFS has open.
    pub fn readable(&self) -> BTreeSet<u64> {
        let below = self.vdevs.values().flat_map(Self::readable);
        let own = (self.vdev_type == "disk" && self.open_path().is_some()).then_some(self.guid);
        below.chain(own).collect()
    }

    fn mark_behind(&mut self, resilver: bool) {
        let written = resilver && self.scan_processed.is_some();
        self.behind = self.vdevs.is_empty() && (written || self.resilver_deferred.is_some());
        for child in self.vdevs.values_mut() {
            child.mark_behind(resilver);
        }
    }

    /// The decimal GUID and the device node of each disk below this device that ZFS has open.
    pub fn open_disks(&self) -> Vec<(String, String)> {
        let below = self.vdevs.values().flat_map(Self::open_disks);
        let own = self.open_path().filter(|_| self.vdev_type == "disk");
        let own = own.map(|path| (self.guid.to_string(), path.to_owned()));
        own.into_iter().chain(below).collect()
    }

    /// The disk below this device with the decimal `guid`.
    pub fn member(&self, guid: &str) -> Option<&Self> {
        if self.vdev_type == "disk" && self.guid.to_string() == guid {
            return Some(self);
        }
        self.vdevs.values().find_map(|child| child.member(guid))
    }
}

fn vdev_guid<'de, D: serde::Deserializer<'de>>(input: D) -> Result<u64, D::Error> {
    decimal(&String::deserialize(input)?).map_err(|_| serde::de::Error::custom("invalid VDEV GUID"))
}

impl Vdev {
    fn validate(
        &self,
        name: &str,
        root: &Vdev,
        guids: &mut BTreeSet<u64>,
    ) -> Result<(), ReadError> {
        if self.name != name || name.trim().is_empty() || !guids.insert(self.guid) {
            return Err(ReadError::InconsistentIdentity);
        }
        if self.state.trim().is_empty()
            || self.vdev_type.trim().is_empty()
            || (matches!(self.vdev_type.as_str(), "root" | "mirror") && self.vdevs.is_empty())
        {
            return Err(ReadError::InvalidOutput);
        }
        for (child, node) in &self.vdevs {
            // `zpool` describes a device named like its pool with the root's identity.
            let repeats_root = node.vdevs.is_empty()
                && child == &root.name
                && (&node.name, node.guid, &node.vdev_type)
                    == (&root.name, root.guid, &root.vdev_type);
            if !repeats_root {
                node.validate(child, root, guids)?;
            }
        }
        Ok(())
    }
}

fn pool_root(name: &str, mut status: Status, guids: &mut BTreeSet<u64>) -> Result<Vdev, ReadError> {
    let mut root = status
        .vdevs
        .remove(name)
        .ok_or(ReadError::InconsistentIdentity)?;
    if name != status.name || root.guid != decimal(&status.pool_guid)? {
        return Err(ReadError::InconsistentIdentity);
    }
    if !status.vdevs.is_empty()
        || root.vdev_type != "root"
        || (status.state == "ONLINE" && root.state != "ONLINE")
    {
        return Err(ReadError::InvalidOutput);
    }
    root.validate(name, &root, guids)?;
    let classes = status.beside.classes().into_iter();
    for (class, group) in classes.chain([("spare", status.beside.spares)]) {
        for (child, mut node) in group {
            if class == "spare" {
                // Pools can share a spare, and one in use also appears among the data.
                node.validate(&child, &root, &mut BTreeSet::new())?;
            } else {
                node.validate(&child, &root, guids)?;
            }
            node.class = class.into();
            if root.vdevs.insert(child, node).is_some() {
                return Err(ReadError::InconsistentIdentity);
            }
        }
    }
    let resilver =
        status.scan_stats["function"] == "RESILVER" && status.scan_stats["state"] == "SCANNING";
    let rebuilds = status.scan_stats["rebuild_stats"].as_object();
    let rebuild = rebuilds.is_some_and(|all| all.values().any(|one| one["state"] == "ACTIVE"));
    root.mark_behind(resilver);
    root.resilvering = resilver || rebuild;
    // The root VDEV can stay ONLINE while the pool is SUSPENDED.
    root.state = status.state;
    if root.state.trim().is_empty() {
        return Err(ReadError::InvalidOutput);
    }
    Ok(root)
}

pub fn pool_status(
    capture: Capture<'_>,
    listed: Option<&[PoolSummary]>,
) -> Result<Topology, ReadError> {
    let mut found = Topology::default();
    for (name, root) in decode_status(capture, pool_root)? {
        match root {
            Ok(root) => {
                found.pools.insert(name, root);
            }
            Err(error) => {
                found.errors.insert(name, error);
            }
        }
    }
    if let Some(list) = listed {
        let guids: BTreeMap<_, _> = list.iter().map(|p| (&p.name, p.guid)).collect();
        let (matching, other): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut found.pools)
            .into_iter()
            .partition(|(name, root)| guids.get(name) == Some(&root.guid));
        found.pools = matching;
        let unmatched = other.into_keys().chain(
            list.iter()
                .filter(|p| !found.pools.contains_key(&p.name))
                .map(|p| p.name.clone()),
        );
        for name in unmatched {
            found
                .errors
                .entry(name)
                .or_insert(ReadError::InconsistentIdentity);
        }
    }
    Ok(found)
}

#[derive(Deserialize)]
struct Features {
    name: String,
    pool_guid: String,
    #[serde(deserialize_with = "unique_objects")]
    properties: BTreeMap<String, Property>,
}

pub fn pool_features(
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
        let health = props.remove("health").map(|p| p.value);
        let mut set = |name| {
            let value = props.remove(name).map(|p| p.value);
            value.filter(|value| !matches!(value.as_str(), "" | "-"))
        };
        let (bootfs, checkpoint) = (set("bootfs"), set("checkpoint").is_some());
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
                health: health.unwrap_or_default(),
                bootfs,
                checkpoint,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_open_disks_are_read() {
        let leaf = |guid: &str, kind: &str, state: &str| json!({ "name": guid, "guid": guid, "vdev_type": kind, "state": state, "path": "/dev/x" });
        let root: Vdev = serde_json::from_value(json!({
            "name": "tank", "guid": "1", "vdev_type": "root", "state": "DEGRADED",
            "vdevs": {
                "2": leaf("2", "disk", "ONLINE"),
                "3": leaf("3", "disk", "FAULTED"),
                "4": leaf("4", "file", "ONLINE"),
            },
        }))
        .unwrap();
        assert_eq!(root.readable(), [2].into());
    }
}
