//! Decode captured OpenZFS pool observations. This module never executes commands.

use std::collections::{BTreeMap, BTreeSet};
use std::{fmt, marker::PhantomData};

use serde::de::{
    self, DeserializeOwned, IgnoredAny, MapAccess, Visitor, value::MapAccessDeserializer,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;

/// One imported pool. Space values are independent native observations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PoolSummary {
    /// A string in JSON: JavaScript numbers lose precision above 2^53.
    #[serde(serialize_with = "crate::format::decimal_string")]
    pub guid: u64,
    pub name: String,
    pub health: String,
    pub size_bytes: u64,
    pub allocated_bytes: u64,
    pub free_bytes: u64,
}

/// Only a complete, successful command may supply bytes to the decoder.
pub enum Capture<'a> {
    Success { stdout: &'a [u8], stderr: &'a [u8] },
    Error(ReadError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadError {
    CommandFailed,
    Unavailable,
    Denied,
    UnsupportedOption,
    TimedOut,
    /// It still runs, and nobody waited for its end.
    Pending,
    Truncated,
    InvalidOutput,
    UnsupportedVersion,
    InconsistentIdentity,
    UnconfirmedEmpty,
}

/// A zero-byte listing needs independent confirmation; populated listings do not.
pub fn parse_pools(
    list: Capture<'_>,
    status: Option<Capture<'_>>,
) -> Result<Vec<PoolSummary>, ReadError> {
    let (stdout, stderr) = list.complete()?;
    if stdout.is_empty() {
        if !stderr.is_empty() {
            return Err(ReadError::UnconfirmedEmpty);
        }
        let (confirmation, diagnostics) = status.ok_or(ReadError::UnconfirmedEmpty)?.complete()?;
        if !diagnostics.is_empty()
            || !decode::<IgnoredAny>(confirmation, "zpool status")?.is_empty()
        {
            return Err(ReadError::UnconfirmedEmpty);
        }
        return Ok(Vec::new());
    }

    let pools = decode::<Pool>(stdout, "zpool list")?;
    let mut guids = BTreeSet::new();
    let mut summaries = Vec::with_capacity(pools.len());
    for (name, pool) in pools {
        let Object(props) = pool.properties;
        let guid = decimal(&pool.pool_guid)?;
        if name.trim().is_empty()
            || name != pool.name
            || guid != decimal(&props.guid.0.value)?
            || !guids.insert(guid)
        {
            return Err(ReadError::InconsistentIdentity);
        }
        if props.health.0.value.trim().is_empty() {
            return Err(ReadError::InvalidOutput);
        }
        summaries.push(PoolSummary {
            guid,
            name,
            health: props.health.0.value,
            size_bytes: decimal(&props.size.0.value)?,
            allocated_bytes: decimal(&props.allocated.0.value)?,
            free_bytes: decimal(&props.free.0.value)?,
        });
    }
    Ok(summaries)
}

impl<'a> Capture<'a> {
    pub(crate) fn complete(self) -> Result<(&'a [u8], &'a [u8]), ReadError> {
        match self {
            Self::Success { stdout, stderr } => Ok((stdout, stderr)),
            Self::Error(error) => Err(error),
        }
    }
}

pub(crate) fn decimal(value: &str) -> Result<u64, ReadError> {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ReadError::InvalidOutput);
    }
    value.parse().map_err(|_| ReadError::InvalidOutput)
}

pub(crate) fn decode<T: DeserializeOwned>(
    bytes: &[u8],
    command: &str,
) -> Result<BTreeMap<String, T>, ReadError> {
    let Object(doc) = serde_json::from_slice::<Object<Document<T>>>(bytes)
        .map_err(|_| ReadError::InvalidOutput)?;
    doc.output_version.0.check(command)?;
    Ok(doc.pools)
}

/// Decode `zpool status` so that one unreadable pool does not hide the others.
///
/// `read` checks one pool and collects the GUIDs it uses. Only an unreadable
/// document fails as a whole.
pub(crate) fn decode_status<T: DeserializeOwned, R>(
    capture: Capture<'_>,
    read: impl Fn(&str, T, &mut BTreeSet<u64>) -> Result<R, ReadError>,
) -> Result<BTreeMap<String, Result<R, ReadError>>, ReadError> {
    let (stdout, stderr) = capture.complete()?;
    if !stderr.is_empty() {
        return Err(ReadError::InvalidOutput);
    }
    let Object(doc) = serde_json::from_slice::<Object<StatusDocument>>(stdout)
        .map_err(|_| ReadError::InvalidOutput)?;
    doc.output_version.0.check("zpool status")?;
    let mut pools = BTreeMap::new();
    let mut owners = BTreeMap::new();
    for (name, raw) in doc.pools {
        let mut guids = BTreeSet::new();
        let mut pool = serde_json::from_str::<Object<T>>(raw.get())
            .map_err(|_| ReadError::InvalidOutput)
            .and_then(|Object(pool)| read(&name, pool, &mut guids));
        for guid in guids {
            // Nothing tells which of the two pools is wrong.
            if let Some(other) = owners.insert(guid, name.clone()) {
                pools.insert(other, Err(ReadError::InconsistentIdentity));
                pool = Err(ReadError::InconsistentIdentity);
            }
        }
        pools.insert(name, pool);
    }
    Ok(pools)
}

#[derive(Deserialize)]
struct StatusDocument {
    output_version: Object<Version>,
    #[serde(deserialize_with = "unique")]
    pools: BTreeMap<String, Box<RawValue>>,
}

#[derive(Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct Document<T> {
    output_version: Object<Version>,
    #[serde(deserialize_with = "unique_objects")]
    pools: BTreeMap<String, T>,
}

// Serde otherwise accepts positional arrays as struct records.
pub(crate) struct Object<T>(pub(crate) T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(Object(PhantomData::<T>))
    }
}

impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<PhantomData<T>> {
    type Value = Object<T>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object")
    }

    fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
        T::deserialize(MapAccessDeserializer::new(map)).map(Object)
    }
}

pub(crate) fn unique_objects<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    let objects: BTreeMap<_, Object<T>> = unique(deserializer)?;
    Ok(objects.into_iter().map(|(k, Object(v))| (k, v)).collect())
}

/// Devices that `zpool status` lists beside the root VDEV instead of below it.
#[derive(Deserialize)]
#[serde(bound = "T: Deserialize<'de>")]
pub(crate) struct Beside<T> {
    #[serde(default, deserialize_with = "unique_objects")]
    special: BTreeMap<String, T>,
    #[serde(default, deserialize_with = "unique_objects")]
    dedup: BTreeMap<String, T>,
    #[serde(default, deserialize_with = "unique_objects")]
    logs: BTreeMap<String, T>,
    #[serde(default, deserialize_with = "unique_objects")]
    l2cache: BTreeMap<String, T>,
    #[serde(default, deserialize_with = "unique_objects")]
    pub(crate) spares: BTreeMap<String, T>,
}

impl<T> Beside<T> {
    /// Take every class but the spares, which can repeat devices, with its name in a VDEV.
    pub(crate) fn classes(&mut self) -> [(&'static str, BTreeMap<String, T>); 4] {
        use std::mem::take;
        [
            ("special", take(&mut self.special)),
            ("dedup", take(&mut self.dedup)),
            ("log", take(&mut self.logs)),
            ("l2cache", take(&mut self.l2cache)),
        ]
    }
}

// A plain map silently keeps only the last occurrence of a name.
fn unique<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    struct Objects<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for Objects<T> {
        type Value = BTreeMap<String, T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("objects keyed by unique name")
        }

        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut objects = BTreeMap::new();
            while let Some((name, value)) = map.next_entry::<String, T>()? {
                if objects.insert(name, value).is_some() {
                    return Err(de::Error::custom("duplicate name"));
                }
            }
            Ok(objects)
        }
    }

    deserializer.deserialize_map(Objects(PhantomData))
}

#[derive(Deserialize)]
pub(crate) struct Version {
    command: String,
    vers_major: u64,
    vers_minor: u64,
}

impl Version {
    pub(crate) fn check(&self, command: &str) -> Result<(), ReadError> {
        if self.command != command {
            return Err(ReadError::InvalidOutput);
        }
        if (self.vers_major, self.vers_minor) != (0, 1) {
            return Err(ReadError::UnsupportedVersion);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Pool {
    name: String,
    pool_guid: String,
    properties: Object<Properties>,
}

#[derive(Deserialize)]
struct Properties {
    guid: Object<Property>,
    health: Object<Property>,
    size: Object<Property>,
    allocated: Object<Property>,
    free: Object<Property>,
}

#[derive(Deserialize)]
pub(crate) struct Property {
    pub(crate) value: String,
}
