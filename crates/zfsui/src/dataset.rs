//! Decode filesystem and volume observations keyed by full dataset name.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::zpool::{Capture, Object, ReadError, Version, decimal, unique_objects};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dataset {
    #[serde(serialize_with = "crate::decimal_string")]
    pub guid: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub referenced_bytes: u64,
    #[serde(flatten)]
    pub kind: DatasetKind,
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
    #[serde(serialize_with = "crate::decimal_string")]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
        let origin = &self.field(key)?.source.0;
        let source = match origin.kind.as_str() {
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
        };
        Ok(Property { value, source })
    }

    fn text(&self, key: &str) -> Result<Property<String>, ReadError> {
        self.property(key, self.value(key)?.to_owned())
    }

    fn bytes(&self, key: &str) -> Result<Property<u64>, ReadError> {
        self.property(key, decimal(self.value(key)?)?)
    }
}

fn decode<T>(
    capture: Capture<'_>,
    command: &str,
    convert: impl Fn(&Record, u64) -> Result<T, ReadError>,
) -> Result<BTreeMap<String, T>, ReadError> {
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
    let mut datasets = BTreeMap::new();
    let mut guids = BTreeSet::new();
    for (name, record) in doc.datasets {
        let guid = decimal(record.value("guid")?)?;
        if name != record.name
            || name.split('/').any(str::is_empty)
            || name.split('/').next() != Some(&record.pool)
            || !guids.insert(guid)
        {
            return Err(ReadError::InconsistentIdentity);
        }
        datasets.insert(name, convert(&record, guid)?);
    }
    Ok(datasets)
}

pub(crate) fn list(capture: Capture<'_>) -> Result<BTreeMap<String, Dataset>, ReadError> {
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

pub(crate) fn properties(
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
