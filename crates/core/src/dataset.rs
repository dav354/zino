//! Decode filesystem, volume and snapshot observations keyed by full native name.

pub mod compare;
mod contents;
mod lifecycle;
pub mod restore;
pub use compare::{Compare, Comparison, Entry as ComparisonEntry};
pub use contents::Contents;
pub(crate) use lifecycle::{bookmarks, snapshot_state};
pub use restore::{FileFacts, RestoreInput, RestoreNames, RestorePlan, RestoreReview};

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::maintenance::valid_pool_name;
use crate::query::{Query, Run, Runner};
use crate::zpool::{Capture, Object, ReadError, Version, decimal, unique_objects};

/// Source and type of what is mounted at exactly this path, from `/proc/self/mounts`.
pub fn mounted<'a>(mounts: &'a str, at: &str) -> Option<(&'a str, &'a str)> {
    // The last one hides the others.
    mounts.lines().rev().find_map(|line| {
        let mut fields = line.split(' ');
        let source = fields.next()?;
        (fields.next() == Some(at)).then_some((source, fields.next()?))
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dataset {
    #[serde(serialize_with = "crate::format::decimal_string")]
    pub guid: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub referenced_bytes: u64,
    #[serde(flatten)]
    pub kind: DatasetKind,
}

impl Dataset {
    /// Where the filesystem is mounted. `legacy` hides that.
    pub fn mounted_at(&self) -> Option<&str> {
        match &self.kind {
            DatasetKind::Filesystem {
                mounted: true,
                mountpoint,
            } => Some(mountpoint.value.as_str()).filter(|path| path.starts_with('/')),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DatasetKind {
    Filesystem {
        mounted: bool,
        mountpoint: Property<String>,
    },
    Volume {
        size_bytes: Property<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DatasetProperties {
    #[serde(serialize_with = "crate::format::decimal_string")]
    pub guid: u64,
    pub compression: Property<String>,
    pub quota_bytes: Option<Property<u64>>,
    pub encryption: Property<String>,
    pub key_status: Option<Property<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Property<T> {
    pub value: T,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Source {
    Local,
    Inherited(String),
    Default,
    Received,
    Temporary,
    None,
    Other(String),
}

#[derive(Deserialize)]
struct Document {
    output_version: Object<Version>,
    #[serde(deserialize_with = "unique_objects")]
    datasets: BTreeMap<String, Record>,
}

#[derive(Deserialize)]
struct Record {
    name: String,
    pool: String,
    dataset: Option<String>,
    snapshot_name: Option<String>,
    createtxg: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    #[serde(deserialize_with = "unique_objects")]
    properties: BTreeMap<String, NativeProperty>,
}

#[derive(Deserialize)]
struct NativeProperty {
    value: String,
    source: Object<Origin>,
}

#[derive(Deserialize)]
struct Origin {
    #[serde(rename = "type")]
    kind: String,
    data: String,
}

impl Record {
    fn field(&self, key: &str) -> Result<&NativeProperty, ReadError> {
        self.properties
            .get(key)
            .filter(|p| !p.value.is_empty())
            .ok_or(ReadError::InvalidOutput)
    }

    fn value(&self, key: &str) -> Result<&str, ReadError> {
        Ok(&self.field(key)?.value)
    }

    fn property<T>(&self, key: &str, value: T) -> Result<Property<T>, ReadError> {
        let source = self.source(&self.field(key)?.source.0)?;
        Ok(Property { value, source })
    }

    fn source(&self, origin: &Origin) -> Result<Source, ReadError> {
        Ok(match origin.kind.as_str() {
            "LOCAL" => Source::Local,
            "DEFAULT" => Source::Default,
            "RECEIVED" => Source::Received,
            "TEMPORARY" => Source::Temporary,
            "NONE" => Source::None,
            "INHERITED" => {
                // A prefix alone would also accept a sibling such as tank/media-old.
                if !self
                    .name
                    .strip_prefix(&origin.data)
                    .is_some_and(|tail| tail.starts_with('/'))
                {
                    return Err(ReadError::InvalidOutput);
                }
                Source::Inherited(origin.data.clone())
            }
            "" => return Err(ReadError::InvalidOutput),
            other => Source::Other(other.to_owned()),
        })
    }

    fn text(&self, key: &str) -> Result<Property<String>, ReadError> {
        self.property(key, self.value(key)?.to_owned())
    }

    fn bytes(&self, key: &str) -> Result<Property<u64>, ReadError> {
        self.property(key, decimal(self.value(key)?)?)
    }
}

fn document(capture: Capture<'_>, command: &str) -> Result<Document, ReadError> {
    let (stdout, stderr) = capture.complete()?;
    let Object(doc) =
        serde_json::from_slice::<Object<Document>>(stdout).map_err(|_| ReadError::InvalidOutput)?;
    doc.output_version.0.check(command)?;
    if !stderr.is_empty()
        && !(command == "zfs list"
            && doc.datasets.is_empty()
            && stderr == b"no datasets available\n")
    {
        return Err(ReadError::InvalidOutput);
    }
    Ok(doc)
}

fn decode<T>(
    capture: Capture<'_>,
    command: &str,
    convert: impl Fn(&Record, u64) -> Result<T, ReadError>,
) -> Result<BTreeMap<String, T>, ReadError> {
    let doc = document(capture, command)?;
    let mut datasets = BTreeMap::new();
    let mut guids = BTreeSet::new();
    for (name, record) in doc.datasets {
        let guid = decimal(record.value("guid")?)?;
        if name != record.name
            || name.split('/').any(str::is_empty)
            || name.contains('@') != (record.kind == "SNAPSHOT")
            || name.split(['/', '@']).next() != Some(&record.pool)
            || !guids.insert(guid)
        {
            return Err(ReadError::InconsistentIdentity);
        }
        datasets.insert(name, convert(&record, guid)?);
    }
    Ok(datasets)
}

/// How OpenZFS shares a filesystem itself: `off`, `on` or options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sharing {
    pub nfs: String,
    pub smb: String,
    /// Whether it can be mounted at all, which `canmount=off` rules out.
    pub mountable: bool,
    /// `setuid` or `devices` is on, so that files of clients can carry rights on this host.
    pub programs: bool,
    /// Both are off here and not only above. A mounted child follows its parent only after it
    /// was mounted again.
    pub protected: bool,
}

pub fn sharing(capture: Capture<'_>) -> Result<BTreeMap<String, Sharing>, ReadError> {
    decode(capture, "zfs get", |record, _| {
        let on = |key| Ok(record.value(key)? != "off");
        let local = |key| Ok(record.text(key)?.source == Source::Local);
        let programs = on("setuid")? || on("devices")?;
        Ok(Sharing {
            programs,
            protected: !programs && local("setuid")? && local("devices")?,
            nfs: record.value("sharenfs")?.into(),
            smb: record.value("sharesmb")?.into(),
            mountable: record.value("canmount")? != "off",
        })
    })
}

/// The filesystems in which ACLs would begin to count with `acltype=posix` on `dataset`.
/// Empty if it is set already.
pub fn without_acls(capture: Capture<'_>, dataset: &str) -> Result<Vec<String>, ReadError> {
    let types = decode(capture, "zfs get", |record, _| {
        record.property("acltype", record.value("acltype")? == "posix")
    })?;
    let own = types.get(dataset).ok_or(ReadError::InconsistentIdentity)?;
    if own.value {
        return Ok(Vec::new());
    }
    let inherits = |name: &str, source: &Source| match source {
        _ if name == dataset => true,
        Source::Default => true,
        // From the dataset or from above it, not from a filesystem in between.
        Source::Inherited(from) => crate::change::in_subtree(dataset, from),
        _ => false,
    };
    let changed = types.into_iter().filter(|(name, acls)| {
        !acls.value && crate::change::in_subtree(name, dataset) && inherits(name, &acls.source)
    });
    Ok(changed.map(|(name, _)| name).collect())
}

pub type Snapshots = BTreeMap<String, SystemTime>;
/// The same with the bytes that only each one holds, if they are known.
pub type SizedSnapshots = BTreeMap<String, (SystemTime, Option<u64>)>;

pub fn valid_name(name: &str) -> bool {
    let mut parts = name.split('/');
    name.len() <= 255
        && parts.next().is_some_and(valid_pool_name)
        && parts.all(|part| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.: ".contains(&b))
        })
}

/// A validated native dataset name, never a snapshot or a component relative to a grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DatasetName<'a>(&'a str);

impl<'a> DatasetName<'a> {
    pub fn parse(name: &'a str) -> Option<Self> {
        valid_name(name).then_some(Self(name))
    }

    pub fn as_str(self) -> &'a str {
        self.0
    }

    pub fn within(self, root: &str) -> bool {
        crate::change::in_subtree(self.0, root)
    }
}

/// An existing snapshot's full name. Creation additionally rejects option prefixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotName<'a> {
    dataset: DatasetName<'a>,
    component: &'a str,
}

impl<'a> SnapshotName<'a> {
    pub fn parse(name: &'a str) -> Option<Self> {
        let (parent, component) = name.split_once('@')?;
        let dataset = DatasetName::parse(parent)?;
        // Unlike creation, an existing component may begin with a hyphen.
        (!component.is_empty()
            && component
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.: ".contains(&b))
            && name.len() <= 255)
            .then_some(Self { dataset, component })
    }

    pub fn dataset(self) -> DatasetName<'a> {
        self.dataset
    }

    pub(crate) fn component(self) -> &'a str {
        self.component
    }
}

impl Record {
    fn snapshot_name(&self) -> Result<SnapshotName<'_>, ReadError> {
        let name = SnapshotName::parse(&self.name).ok_or(ReadError::InconsistentIdentity)?;
        if self.kind != "SNAPSHOT"
            || self.dataset.as_deref() != Some(name.dataset.0)
            || self.snapshot_name.as_deref() != Some(name.component)
        {
            return Err(ReadError::InconsistentIdentity);
        }
        Ok(name)
    }
}

/// Snapshots of `root`, and with `recursive` of its descendants, keyed by full name.
pub fn snapshots(
    capture: Capture<'_>,
    root: &str,
    recursive: bool,
) -> Result<Snapshots, ReadError> {
    let sized = sized_snapshots(capture, root, recursive)?;
    let times = sized.into_iter().map(|(name, (time, _))| (name, time));
    Ok(times.collect())
}

fn sized_snapshots(
    capture: Capture<'_>,
    root: &str,
    recursive: bool,
) -> Result<SizedSnapshots, ReadError> {
    decode(capture, "zfs list", |record, _| {
        let parent = record.snapshot_name()?.dataset;
        if !(parent.0 == root || recursive && parent.within(root)) {
            return Err(ReadError::InconsistentIdentity);
        }
        let seconds = decimal(record.value("creation")?)?;
        // RFC 3339 ends at 9999-12-31T23:59:59Z.
        if seconds > 253_402_300_799 {
            return Err(ReadError::InvalidOutput);
        }
        let used = record.value("used").and_then(decimal).ok();
        Ok((UNIX_EPOCH + Duration::from_secs(seconds), used))
    })
}

/// The same in seconds since the epoch.
pub(crate) fn snapshot_times(
    capture: Capture<'_>,
    root: &str,
    recursive: bool,
) -> Result<BTreeMap<String, u64>, ReadError> {
    let seconds = |at: SystemTime| at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let all = snapshots(capture, root, recursive)?;
    Ok(all
        .into_iter()
        .map(|(name, at)| (name, seconds(at)))
        .collect())
}

pub fn snapshot_guids(
    capture: Capture<'_>,
    dataset: &str,
) -> Result<BTreeMap<String, u64>, ReadError> {
    decode(capture, "zfs list", |record, guid| {
        if record.snapshot_name()?.dataset.as_str() != dataset {
            return Err(ReadError::InconsistentIdentity);
        }
        Ok(guid)
    })
}

/// One filesystem or volume, or `None` if it does not exist.
pub async fn find<F: Future<Output = Run> + Send>(
    read: impl Fn(Query) -> F,
    name: &str,
) -> Result<Option<Dataset>, ReadError> {
    let one = read(Query::Dataset(name.into())).await;
    if let Ok(mut one) = list(one.capture())
        && let Some(dataset) = one.remove(name)
    {
        return Ok(Some(dataset));
    }
    // That fails alike for a missing dataset and for any other trouble.
    let all = list(read(Query::DatasetList).await.capture())?;
    Ok(all.into_iter().find_map(|(n, d)| (n == name).then_some(d)))
}

pub async fn observe_snapshots(
    runner: &impl Runner,
    listed: &Result<BTreeMap<String, Dataset>, ReadError>,
    selection: &str,
) -> Result<SizedSnapshots, ReadError> {
    let (name, dataset) = listed
        .as_ref()
        .map_err(|e| *e)?
        .get_key_value(selection)
        .filter(|(name, _)| valid_name(name))
        .ok_or(ReadError::InconsistentIdentity)?;
    let result = runner.run(Query::Snapshots(name.clone())).await;
    let rows = sized_snapshots(result.capture(), name, false)?;
    // A snapshot GUID does not identify its parent, which may have been replaced.
    let current = find(|query| runner.run(query), name).await?;
    if current.map(|d| d.guid) != Some(dataset.guid) {
        return Err(ReadError::InconsistentIdentity);
    }
    Ok(rows)
}

/// What depends on a dataset or its snapshots, read without privileges.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dependencies {
    /// The snapshot this dataset was cloned from.
    pub origin: Option<String>,
    pub used_by_snapshots: u64,
    pub used_by_dataset: u64,
    pub used_by_children: u64,
    pub used_by_refreservation: u64,
    pub encryption_root: Option<String>,
    /// Clones and user holds per snapshot, keyed by full name.
    pub snapshots: BTreeMap<String, SnapshotDependencies>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotDependencies {
    pub clones: Vec<String>,
    pub holds: u64,
}

fn optional(value: &str) -> Option<String> {
    (value != "-").then(|| value.to_owned())
}

fn dependencies(capture: Capture<'_>, target: &str, guid: u64) -> Result<Dependencies, ReadError> {
    enum Entry {
        Own(Dependencies),
        Snapshot(SnapshotDependencies),
        /// A child dataset; `-d 1` includes them.
        Other,
    }
    let entries = decode(capture, "zfs get", |record, found| {
        if record.name == target {
            if found != guid || record.kind == "SNAPSHOT" {
                return Err(ReadError::InconsistentIdentity);
            }
            return Ok(Entry::Own(Dependencies {
                origin: optional(record.value("origin")?),
                used_by_snapshots: decimal(record.value("usedbysnapshots")?)?,
                used_by_dataset: decimal(record.value("usedbydataset")?)?,
                used_by_children: decimal(record.value("usedbychildren")?)?,
                used_by_refreservation: decimal(record.value("usedbyrefreservation")?)?,
                encryption_root: optional(record.value("encryptionroot")?),
                snapshots: BTreeMap::new(),
            }));
        }
        if record.kind != "SNAPSHOT" || record.snapshot_name()?.dataset.0 != target {
            return Ok(Entry::Other);
        }
        Ok(Entry::Snapshot(record.snapshot_dependencies()?))
    })?;
    let mut deps = None;
    let mut snapshots = BTreeMap::new();
    for (name, entry) in entries {
        match entry {
            Entry::Own(own) => deps = Some(own),
            Entry::Snapshot(snapshot) => {
                snapshots.insert(name, snapshot);
            }
            Entry::Other => {}
        }
    }
    // Without the dataset's own record nothing proves the snapshots belong to it.
    let mut deps = deps.ok_or(ReadError::InconsistentIdentity)?;
    deps.snapshots = snapshots;
    Ok(deps)
}

/// Read the selection's dependencies; a replaced dataset is an inconsistent reading.
pub async fn observe_dependencies(
    runner: &impl Runner,
    listed: &Result<BTreeMap<String, Dataset>, ReadError>,
    selection: &str,
) -> Result<Dependencies, ReadError> {
    let (name, dataset) = listed
        .as_ref()
        .map_err(|e| *e)?
        .get_key_value(selection)
        .filter(|(name, _)| valid_name(name))
        .ok_or(ReadError::InconsistentIdentity)?;
    let result = runner.run(Query::Dependencies(name.clone())).await;
    dependencies(result.capture(), name, dataset.guid)
}

/// The properties a reviewed change may touch, as one dataset reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settable {
    pub guid: u64,
    /// Only the properties that apply to this type; `-` is omitted.
    pub values: BTreeMap<crate::change::Setting, Property<String>>,
}

pub fn settable(capture: Capture<'_>) -> Result<BTreeMap<String, Settable>, ReadError> {
    decode(capture, "zfs get", |record, guid| {
        if !matches!(record.kind.as_str(), "FILESYSTEM" | "VOLUME") {
            return Err(ReadError::InvalidOutput);
        }
        let mut values = BTreeMap::new();
        for setting in crate::change::SETTINGS {
            let key = setting.name();
            let field = record.field(key)?;
            if field.value == "-" {
                if field.source.0.kind != "NONE" {
                    return Err(ReadError::InvalidOutput);
                }
                continue;
            }
            values.insert(setting, record.text(key)?);
        }
        Ok(Settable { guid, values })
    })
}

/// Every native and user property of one dataset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllProperties {
    pub guid: u64,
    pub(crate) volume: bool,
    pub(crate) values: BTreeMap<String, Property<String>>,
}

pub fn all_properties(capture: Capture<'_>, name: &str) -> Result<AllProperties, ReadError> {
    let mut datasets = decode(capture, "zfs get", |record, guid| {
        let values = record.properties.iter().map(|(key, native)| {
            // A user property may be empty.
            let value = native.value.clone();
            let source = record.source(&native.source.0)?;
            Ok((key.clone(), Property { value, source }))
        });
        Ok(AllProperties {
            guid,
            volume: record.kind == "VOLUME",
            values: values.collect::<Result<_, ReadError>>()?,
        })
    })?;
    match (datasets.remove(name), datasets.is_empty()) {
        (Some(properties), true) => Ok(properties),
        _ => Err(ReadError::InconsistentIdentity),
    }
}

/// Add the default quotas to `settable` from a reading of [`Query::DefaultQuotas`].
pub fn add_default_quotas(
    settable: &mut BTreeMap<String, Settable>,
    capture: Capture<'_>,
) -> Result<(), ReadError> {
    let quotas = decode(capture, "zfs get", |record, guid| {
        let mut values = Vec::new();
        if record.kind == "VOLUME" {
            return Ok((guid, values));
        }
        for setting in crate::change::DEFAULT_QUOTAS {
            let bytes = record.bytes(setting.name())?;
            let source = match bytes.value {
                0 => Source::Default,
                _ => Source::Local,
            };
            let value = bytes.value.to_string();
            values.push((setting, Property { value, source }));
        }
        Ok((guid, values))
    })?;
    for (name, (guid, values)) in quotas {
        // A dataset created or replaced between the readings keeps none.
        if let Some(entry) = settable.get_mut(&name).filter(|s| s.guid == guid) {
            entry.values.extend(values);
        }
    }
    Ok(())
}

pub fn keys(
    capture: Capture<'_>,
    pool: &str,
) -> Result<BTreeMap<String, crate::change::KeyState>, ReadError> {
    use crate::change::{KeyMount, KeyState};
    let reading = decode(capture, "zfs get", |record, guid| {
        if !valid_name(&record.name) || record.pool != pool {
            return Err(ReadError::InconsistentIdentity);
        }
        let mount = match (record.kind.as_str(), record.value("mounted")?) {
            ("FILESYSTEM", mounted @ ("yes" | "no")) => Some(KeyMount {
                mounted: mounted == "yes",
                mountpoint: record.value("mountpoint")?.into(),
                canmount: record.value("canmount")?.into(),
                shared: record.value("sharenfs")? != "off" || record.value("sharesmb")? != "off",
            }),
            ("VOLUME", "-") => None,
            _ => return Err(ReadError::InvalidOutput),
        };
        let root = record.value("encryptionroot")?;
        if root != "-" && (!valid_name(root) || root.split('/').next() != Some(pool)) {
            return Err(ReadError::InconsistentIdentity);
        }
        Ok(KeyState {
            guid,
            mount,
            root: root.into(),
            format: record.value("keyformat")?.into(),
            location: record.value("keylocation")?.into(),
            status: record.value("keystatus")?.into(),
        })
    })?;
    if !reading.contains_key(pool)
        || reading.values().any(|key| {
            key.root != "-"
                && !reading
                    .get(&key.root)
                    .is_some_and(|root| root.root == key.root)
        })
    {
        return Err(ReadError::InconsistentIdentity);
    }
    Ok(reading)
}

pub fn list(capture: Capture<'_>) -> Result<BTreeMap<String, Dataset>, ReadError> {
    decode(capture, "zfs list", |record, guid| {
        let kind = match (record.kind.as_str(), record.value("type")?) {
            ("FILESYSTEM", "filesystem") if record.value("volsize")? == "-" => {
                let mounted = match record.value("mounted")? {
                    "yes" => true,
                    "no" => false,
                    _ => return Err(ReadError::InvalidOutput),
                };
                DatasetKind::Filesystem {
                    mounted,
                    mountpoint: record.text("mountpoint")?,
                }
            }
            ("VOLUME", "volume")
                if record.value("mounted")? == "-" && record.value("mountpoint")? == "-" =>
            {
                DatasetKind::Volume {
                    size_bytes: record.bytes("volsize")?,
                }
            }
            _ => return Err(ReadError::InvalidOutput),
        };
        Ok(Dataset {
            guid,
            kind,
            used_bytes: decimal(record.value("used")?)?,
            available_bytes: decimal(record.value("available")?)?,
            referenced_bytes: decimal(record.value("referenced")?)?,
        })
    })
}

pub(crate) fn origin(capture: Capture<'_>, name: &str, guid: u64) -> Result<String, ReadError> {
    let mut origins = decode(capture, "zfs get", |record, found| {
        if !matches!(record.kind.as_str(), "FILESYSTEM" | "VOLUME")
            || found != guid
            || record.name != name
        {
            return Err(ReadError::InconsistentIdentity);
        }
        Ok(record.value("origin")?.to_owned())
    })?;
    origins.remove(name).ok_or(ReadError::InvalidOutput)
}

/// The filesystems mounted below `path`.
pub fn mounted_below<'a>(datasets: &'a BTreeMap<String, Dataset>, path: &str) -> Vec<&'a str> {
    let above = path.trim_end_matches('/');
    let below = |dataset: &Dataset| {
        let rest = dataset.mounted_at().and_then(|at| at.strip_prefix(above));
        rest.is_some_and(|rest| rest.len() > 1 && rest.starts_with('/'))
    };
    let found = datasets.iter().filter(|(_, dataset)| below(dataset));
    found.map(|(name, _)| name.as_str()).collect()
}

pub fn volume_block_size(capture: Capture<'_>, name: &str, guid: u64) -> Result<u64, ReadError> {
    let blocks = decode(capture, "zfs get", |record, found| {
        if record.kind != "VOLUME" || found != guid || record.name != name {
            return Err(ReadError::InconsistentIdentity);
        }
        decimal(record.value("volblocksize")?)
    })?;
    blocks.get(name).copied().ok_or(ReadError::InvalidOutput)
}

impl DatasetProperties {
    pub fn unlocked(&self) -> bool {
        match &self.key_status {
            None => self.encryption.value == "off",
            Some(status) => status.value == "available",
        }
    }
}

pub fn properties(
    capture: Capture<'_>,
    listed: Option<&BTreeMap<String, Dataset>>,
) -> Result<BTreeMap<String, DatasetProperties>, ReadError> {
    let properties = decode(capture, "zfs get", |record, guid| {
        let volume = match record.kind.as_str() {
            "FILESYSTEM" => false,
            "VOLUME" => true,
            _ => return Err(ReadError::InvalidOutput),
        };
        if let Some(list) = listed
            && list.get(&record.name).is_none_or(|dataset| {
                dataset.guid != guid || matches!(dataset.kind, DatasetKind::Volume { .. }) != volume
            })
        {
            return Err(ReadError::InconsistentIdentity);
        }
        let quota_bytes = match (volume, record.value("quota")?) {
            (true, "-") => None,
            (true, _) => return Err(ReadError::InvalidOutput),
            (false, _) => Some(record.bytes("quota")?),
        };
        let key_status = match record.value("keystatus")? {
            "-" => None,
            _ => Some(record.text("keystatus")?),
        };
        Ok(DatasetProperties {
            guid,
            quota_bytes,
            key_status,
            compression: record.text("compression")?,
            encryption: record.text("encryption")?,
        })
    })?;
    if listed.is_some_and(|list| list.len() != properties.len()) {
        return Err(ReadError::InconsistentIdentity);
    }
    Ok(properties)
}
