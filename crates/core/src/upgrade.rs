//! Features that a pool lacks, and the one command that enables them (ADR 0055).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::dataset::mounted;
use crate::discovery::{PoolFeatures, pool_features};
use crate::query::Run;
use crate::reason::Reason;
use crate::zpool::ReadError;

/// The module describes each of its features in a directory here.
pub const FEATURES: &str = "/sys/module/zfs/features.pool";
/// A file of the operator hides one of OpenZFS with the same name.
pub const OWN_LISTS: &str = "/etc/zfs/compatibility.d";
pub const SHIPPED_LISTS: &str = "/usr/share/zfs/compatibility.d";
/// `zpool` reads no longer ones.
const MAX_LIST: usize = 16 * 1024;
/// `zpool upgrade` leaves these out, which nothing on the host tells.
const MANUAL: [&str; 1] = ["dynamic_gang_header"];
/// Active with the first change of the pool, although the module does not mark them so.
const SOON_ACTIVE: [&str; 3] = ["enabled_txg", "log_spacemap", "spacemap_histogram"];
const PREFIX: &str = "feature@";

/// ZFS refuses every change of a pool in this state.
const SUSPENDED: &str = "SUSPENDED";

/// What the module says about one of its features.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    pub text: String,
    /// It is active as soon as it is enabled.
    pub at_once: bool,
}

/// Files by their name.
pub type Lists = BTreeMap<String, String>;

/// What the host says about features beside the state of its pools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub about: Result<BTreeMap<String, About>, ReadError>,
    pub own: Result<Lists, ReadError>,
    pub shipped: Result<Lists, ReadError>,
    /// `/proc/self/mounts`.
    pub mounts: Result<String, ReadError>,
}

impl Default for Host {
    fn default() -> Self {
        let unread = ReadError::Unavailable;
        Self {
            about: Err(unread),
            own: Err(unread),
            shipped: Err(unread),
            mounts: Err(unread),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    Read(ReadError),
    NotImported,
    /// The pool waits for its devices.
    Suspended,
    /// `zpool` cannot use this file that `compatibility` names, so an upgrade would fail.
    Compatibility(String),
    /// `zpool upgrade` would enable nothing.
    Complete,
}

impl From<ReadError> for Refused {
    fn from(error: ReadError) -> Self {
        Self::Read(error)
    }
}

impl Refused {
    /// The reason of the helper for the same.
    pub fn reason(&self) -> Reason {
        match self {
            Self::Read(_) => Reason::StatusFailed,
            Self::NotImported => Reason::UnknownPool,
            Self::Suspended => Reason::PoolSuspended,
            Self::Compatibility(_) | Self::Complete => Reason::Stale,
        }
    }
}

/// The names in a compatibility file, or `None` if `zpool` does not take the file.
fn words(text: &str) -> Option<BTreeSet<&str>> {
    let text = text.strip_suffix('\n').filter(|_| text.len() <= MAX_LIST)?;
    let lines = text.lines().map(|line| line.split('#').next());
    let words = lines
        .flatten()
        .flat_map(|line| line.split([',', ' ', '\t']));
    Some(words.filter(|word| !word.is_empty()).collect())
}

/// `OpenZFS 2.1` for `openzfs-2.1-linux`, with numbers to sort by.
fn release(file: &str) -> Option<(Vec<u32>, String)> {
    let file = file.strip_suffix("-linux").unwrap_or(file);
    let (name, number) = match file.strip_prefix("openzfs-") {
        Some(number) => ("OpenZFS", number),
        None => ("ZFS on Linux", file.strip_prefix("zol-")?),
    };
    let parts = number.split('.').map(|part| part.parse().ok());
    Some((parts.collect::<Option<_>>()?, format!("{name} {number}")))
}

impl Host {
    /// The first release on Linux that knows all `features`, as far as the files of OpenZFS tell.
    pub fn first_release<'a>(
        &self,
        features: impl IntoIterator<Item = &'a str> + Clone,
    ) -> Option<String> {
        let lists = self.shipped.as_ref().ok()?.iter();
        let mut releases: Vec<_> = lists
            .filter_map(|(file, text)| Some((release(file)?, words(text)?)))
            .collect();
        releases.sort();
        let knows = |known: &BTreeSet<&str>| {
            let mut features = features.clone().into_iter();
            features.all(|feature| known.contains(feature))
        };
        let mut releases = releases.into_iter();
        releases.find_map(|((_, name), known)| knows(&known).then_some(name))
    }

    /// Whether `compatibility` lets an upgrade enable each of the features that `zpool` knows.
    fn permitted<'a>(
        &self,
        compatibility: &str,
        known: &BTreeSet<&'a str>,
    ) -> Result<BTreeSet<&'a str>, Refused> {
        let mut permitted = known.clone();
        match compatibility {
            "" | "-" | "off" => return Ok(permitted),
            "legacy" => return Ok(BTreeSet::new()),
            _ => {}
        }
        for file in compatibility.split(',').filter(|file| !file.is_empty()) {
            let unusable = || Refused::Compatibility(file.to_owned());
            let own = self.own.as_ref().map_err(|error| *error)?.get(file);
            let text = match own {
                Some(text) => text,
                None => {
                    let shipped = self.shipped.as_ref().map_err(|error| *error)?;
                    shipped.get(file).ok_or_else(unusable)?
                }
            };
            let words = words(text).ok_or_else(unusable)?;
            // `zpool` takes an unknown name only in a file of OpenZFS.
            if own.is_some() && !words.is_subset(known) {
                return Err(unusable());
            }
            permitted.retain(|feature| words.contains(feature));
        }
        Ok(permitted)
    }

    /// The dataset with the files of `/boot`, if they are on ZFS.
    fn boot(&self) -> Result<Option<&str>, ReadError> {
        let mounts = self.mounts.as_ref().map_err(|error| *error)?;
        let found = mounted(mounts, "/boot").or_else(|| mounted(mounts, "/"));
        let (source, kind) = found.ok_or(ReadError::InvalidOutput)?;
        Ok((kind == "zfs").then_some(source))
    }
}

/// The features that the installed OpenZFS supports and a pool has not enabled, without those that
/// its property `compatibility` leaves out.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// What `zpool upgrade` enables.
    pub upgrade: Vec<String>,
    /// What only `zpool set` enables.
    pub manual: Vec<String>,
}

impl Missing {
    pub fn of(pool: &PoolFeatures, host: &Host) -> Result<Self, Refused> {
        let flags = || {
            let flags = pool.flags.iter();
            flags.filter_map(|(flag, state)| Some((flag.strip_prefix(PREFIX)?, state.as_str())))
        };
        let known = flags().map(|(name, _)| name).collect();
        let compatibility = pool.compatibility.as_deref().unwrap_or_default();
        let permitted = host.permitted(compatibility, &known)?;
        let mut missing = Self::default();
        for (name, state) in flags() {
            let list = match state == "disabled" && permitted.contains(name) {
                false => continue,
                true if MANUAL.contains(&name) => &mut missing.manual,
                true => &mut missing.upgrade,
            };
            list.push(name.to_owned());
        }
        Ok(missing)
    }
}

pub fn suspended(pool: &PoolFeatures) -> bool {
    pool.health == SUSPENDED
}

/// A reviewed upgrade with everything that the review said about the pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpgradePlan {
    pub pool: String,
    /// A string, like every GUID in the API.
    pub guid: String,
    pub compatibility: String,
    pub enables: Vec<String>,
    /// Those of them that are active at once.
    pub at_once: Vec<String>,
    /// The first release that knows every feature of the pool afterwards.
    pub release: Option<String>,
    /// The host starts from this pool.
    pub boot: bool,
    pub health: String,
    pub readonly: bool,
    pub checkpoint: bool,
}

/// The features of `pool` as this reading says.
fn read(features: &Run, pool: &str) -> Result<Option<(u64, PoolFeatures)>, ReadError> {
    let pools = pool_features(features.capture(), None)?;
    Ok(pools.into_iter().find(|(_, found)| found.name == pool))
}

/// Which of `features` the pool with this name and GUID has enabled now.
pub fn enabled(features: &Run, plan: &UpgradePlan) -> Result<Vec<String>, ReadError> {
    let (guid, found) = read(features, &plan.pool)?.ok_or(ReadError::InconsistentIdentity)?;
    if guid.to_string() != plan.guid {
        return Err(ReadError::InconsistentIdentity);
    }
    let on = |name: &&String| {
        let state = found.flags.get(&format!("{PREFIX}{name}"));
        state.is_some_and(|state| state != "disabled")
    };
    Ok(plan.enables.iter().filter(on).cloned().collect())
}

impl UpgradePlan {
    /// Plan from the answer to [`crate::query::Query::PoolFeatures`].
    pub fn inspect(features: &Run, host: &Host, pool: &str) -> Result<Self, Refused> {
        let (guid, found) = read(features, pool)?.ok_or(Refused::NotImported)?;
        if suspended(&found) {
            return Err(Refused::Suspended);
        }
        let enables = Missing::of(&found, host)?.upgrade;
        if enables.is_empty() {
            return Err(Refused::Complete);
        }
        let about = host.about.as_ref().map_err(|error| *error)?;
        let at_once = enables.iter().filter(|name| {
            SOON_ACTIVE.contains(&name.as_str())
                || about.get(*name).is_some_and(|about| about.at_once)
        });
        let at_once = at_once.cloned().collect();
        let in_use = found.flags.iter().filter(|(_, state)| *state != "disabled");
        // A feature that this OpenZFS does not know has no name that a file could have.
        let in_use = in_use.map(|(flag, _)| flag.strip_prefix(PREFIX).unwrap_or(flag));
        let after = in_use.chain(enables.iter().map(String::as_str));
        let release = host.first_release(after);
        let boot = host.boot()?.and_then(|dataset| dataset.split('/').next());
        let boot = match found.bootfs.is_some() {
            // Another pool with `/boot` carries what the boot loader reads.
            true => boot.is_none_or(|boot| boot == pool),
            false => boot == Some(pool),
        };
        Ok(Self {
            pool: pool.to_owned(),
            guid: guid.to_string(),
            compatibility: found.compatibility.unwrap_or_default(),
            enables,
            at_once,
            release,
            boot,
            health: found.health,
            readonly: found.readonly.as_deref() == Some("on"),
            checkpoint: found.checkpoint,
        })
    }

    /// The fixed arguments for `/usr/sbin/zpool`. A pool name never looks like an option.
    pub fn args(&self) -> Vec<String> {
        vec!["upgrade".to_owned(), self.pool.clone()]
    }
}
