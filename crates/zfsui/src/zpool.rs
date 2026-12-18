//! Decode captured OpenZFS pool observations. This module never executes commands.

use std::collections::{BTreeMap, BTreeSet};

use std::{fmt, marker::PhantomData};

use serde::de::{
    self, DeserializeOwned, IgnoredAny, MapAccess, Visitor, value::MapAccessDeserializer,
};
use serde::{Deserialize, Deserializer};

use crate::PoolSummary;

/// Only a complete, successful command may supply bytes to the decoder.
pub enum Capture<'a> {
    Success { stdout: &'a [u8], stderr: &'a [u8] },
    Failed,
    TimedOut,
    Truncated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadError {
    CommandFailed,
    TimedOut,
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
    fn complete(self) -> Result<(&'a [u8], &'a [u8]), ReadError> {
        match self {
            Self::Success { stdout, stderr } => Ok((stdout, stderr)),
            Self::Failed => Err(ReadError::CommandFailed),
            Self::TimedOut => Err(ReadError::TimedOut),
            Self::Truncated => Err(ReadError::Truncated),
        }
    }
}

fn decimal(value: &str) -> Result<u64, ReadError> {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ReadError::InvalidOutput);
    }
    value.parse().map_err(|_| ReadError::InvalidOutput)
}

fn decode<T: DeserializeOwned>(
    bytes: &[u8],
    command: &str,
) -> Result<BTreeMap<String, T>, ReadError> {
    let Object(doc) = serde_json::from_slice::<Object<Document<T>>>(bytes)
        .map_err(|_| ReadError::InvalidOutput)?;
    let Object(version) = doc.output_version;
    if version.command != command {
        return Err(ReadError::InvalidOutput);
    }
    if (version.vers_major, version.vers_minor) != (0, 1) {
        return Err(ReadError::UnsupportedVersion);
    }
    Ok(doc.pools)
}

#[derive(Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
struct Document<T> {
    output_version: Object<Version>,
    #[serde(deserialize_with = "unique_pools")]
    pools: BTreeMap<String, T>,
}

// Serde otherwise accepts positional arrays as struct records.
struct Object<T>(T);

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

// A plain map silently keeps only the last occurrence of a pool name.
fn unique_pools<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    struct Pools<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for Pools<T> {
        type Value = BTreeMap<String, T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("pools keyed by unique name")
        }

        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut pools = BTreeMap::new();
            while let Some((name, Object(pool))) = map.next_entry::<String, Object<T>>()? {
                if pools.insert(name, pool).is_some() {
                    return Err(de::Error::custom("duplicate pool name"));
                }
            }
            Ok(pools)
        }
    }

    deserializer.deserialize_map(Pools(PhantomData))
}

#[derive(Deserialize)]
struct Version {
    command: String,
    vers_major: u64,
    vers_minor: u64,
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
struct Property {
    value: String,
}
