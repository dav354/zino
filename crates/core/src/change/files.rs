//! Apply new properties to files that already exist (ADR 0043).

use std::collections::BTreeMap;
use std::future::Future;

use serde::{Deserialize, Serialize};

use super::directory::writable;
use super::{Setting, Target, in_subtree};
use crate::acl::Permissions;
use crate::dataset::{self, AllProperties, Source, valid_name};
use crate::discovery::{PoolFeatures, Versions, pool_features, pool_flag, versions};
use crate::native::NativeText;
use crate::query::{Query, Run};
use crate::zpool::ReadError;

/// The first OpenZFS with `zfs rewrite`.
const REWRITE: [u64; 3] = [2, 3, 4];
/// Lets a rewrite keep the birth times of blocks, so that incremental sends skip them.
pub const PHYSICAL_REWRITE: &str = "feature@physical_rewrite";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FileAction {
    /// Write every file again in place, so that it takes the current properties.
    Rewrite,
    /// Copy every file to a new dataset with this record size in bytes and swap the names.
    Recordsize(String),
    /// Give everything the access that the top directory has now (ADR 0047).
    Permissions(Box<Permissions>),
}

/// Work on the files of one filesystem, without its descendants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileWork {
    pub dataset: Target,
    pub action: FileAction,
    /// The reviewed record size of the original, in bytes, for a copy only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_from: Option<u64>,
    /// Whether a rewrite keeps the birth times of blocks.
    pub physical: bool,
}

/// Work that the current state allows, with the readings it was planned from.
pub struct PlannedFiles {
    pub work: FileWork,
    pub source: AllProperties,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FilesBlocked {
    Read(&'static str, ReadError),
    Missing,
    Unmounted,
    /// The state does not allow it, for this reason.
    State(&'static str),
}

/// What the copy does not take over as it is: chosen anew, set after the swap or bound to
/// the encryption root.
const NOT_COPIED: [&str; 8] = [
    "recordsize",
    "mountpoint",
    "canmount",
    "encryption",
    "keyformat",
    "keylocation",
    "pbkdf2iters",
    "version",
];
/// Sharing a dataset is for its users, so these follow after the swap.
const SHARES: [&str; 2] = ["sharenfs", "sharesmb"];
/// Fixed at creation; OpenZFS reports no source for them.
const AT_CREATION: [&str; 3] = ["casesensitivity", "normalization", "utf8only"];

/// Whether both parts of OpenZFS have `zfs rewrite`.
pub fn can_rewrite(versions: &Versions) -> bool {
    let new_enough = |version: &Result<String, ReadError>, prefix| {
        version
            .as_ref()
            .ok()
            .and_then(|v| v.strip_prefix(prefix))
            .and_then(numbers)
            .is_some_and(|v| v >= REWRITE)
    };
    new_enough(&versions.userland, "zfs-") && new_enough(&versions.module, "zfs-kmod-")
}

/// Whether the pool of `dataset` can keep the birth times of rewritten blocks.
pub fn keeps_birth_times(features: &BTreeMap<u64, PoolFeatures>, dataset: &str) -> bool {
    let state = pool_flag(features, dataset, PHYSICAL_REWRITE);
    matches!(state, Some("enabled" | "active"))
}

/// The arguments that rewrite every file below `at`, without other filesystems mounted there.
pub fn rewrite_args(physical: bool, at: &str) -> Vec<&str> {
    let mut args = vec!["rewrite", "-r", "-x"];
    if physical {
        args.push("-P");
    }
    args.push(at);
    args
}

/// The arguments that copy every file, or only compare both sides. Archive with hard links, ACLs,
/// extended attributes and holes, and without the snapshots that `snapdir=visible` shows.
pub fn rsync_args<'a>(compare: bool, from: &'a str, to: &'a str) -> Vec<&'a str> {
    let mut args = vec!["-aHAXSx", "--numeric-ids", "--delete", "--exclude=/.zfs"];
    if compare {
        args.extend(["--dry-run", "--checksum", "--itemize-changes"]);
    }
    args.extend([from, to]);
    args
}

/// The three leading numbers of a version such as `2.4.4-pve1`.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version
        .split(|c: char| !c.is_ascii_digit())
        .map(|part| part.parse().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

fn set(name: &str, value: &str) -> String {
    format!("{name}={value}")
}

fn args(command: &[&str]) -> Vec<String> {
    command.iter().map(|arg| (*arg).to_owned()).collect()
}

impl FileWork {
    pub fn well_formed(&self) -> bool {
        valid_name(&self.dataset.name)
            && self.copy_from.is_some() == matches!(self.action, FileAction::Recordsize(_))
            && match &self.action {
                FileAction::Rewrite => true,
                FileAction::Recordsize(size) => {
                    Setting::Recordsize.canonical(size).as_ref() == Some(size)
                        && valid_name(&self.copy())
                }
                FileAction::Permissions(top) => writable(top),
            }
    }

    /// The name of the new dataset until the swap.
    pub fn copy(&self) -> String {
        format!("{}-new", self.dataset.name)
    }

    /// The name of the original after the swap.
    pub fn original(&self) -> String {
        format!("{}-old", self.dataset.name)
    }

    pub async fn inspect<F: Future<Output = Run> + Send>(
        read: impl Fn(Query) -> F,
        name: &str,
        action: &FileAction,
        grant: &str,
    ) -> Result<PlannedFiles, FilesBlocked> {
        use FilesBlocked::{Missing, Read, State, Unmounted};
        let listed = dataset::list(read(Query::DatasetList).await.capture())
            .map_err(|e| Read("datasets", e))?;
        let dataset = listed.get(name).ok_or(Missing)?;
        let all = async |name: &str| {
            let run = read(Query::AllProperties(name.into())).await;
            dataset::all_properties(run.capture(), name).map_err(|e| Read("dataset properties", e))
        };
        let source = all(name).await?;
        if source.guid != dataset.guid {
            return Err(Read("datasets", ReadError::InconsistentIdentity));
        }
        if source.volume {
            return Err(State("A volume has no files."));
        }
        if source.value("mounted") != Some("yes") {
            return Err(Unmounted);
        }
        if source.value("readonly") != Some("off") {
            return Err(State("The filesystem is read-only."));
        }
        let mut work = Self {
            dataset: Target {
                name: name.into(),
                guid: source.guid.to_string(),
            },
            action: action.clone(),
            copy_from: None,
            physical: false,
        };
        let size = match action {
            FileAction::Rewrite => {
                if !can_rewrite(&versions(read(Query::Version).await.capture())) {
                    return Err(State("zfs rewrite needs OpenZFS 2.3.4 or newer."));
                }
                let features = pool_features(read(Query::PoolFeatures).await.capture(), None)
                    .map_err(|e| Read("pool features", e))?;
                work.physical = keeps_birth_times(&features, name);
                return Ok(PlannedFiles { work, source });
            }
            // The permissions are not a property, so whoever plans this compares them.
            FileAction::Permissions(_) if work.well_formed() => {
                return Ok(PlannedFiles { work, source });
            }
            FileAction::Permissions(_) => {
                return Err(State(
                    "The top directory has permissions that Zino does not set. Change them with Owner and permissions first.",
                ));
            }
            FileAction::Recordsize(size) => size,
        };
        work.copy_from = Some(
            source
                .bytes("recordsize")
                .ok_or(Read("record size", ReadError::InvalidOutput))?,
        );
        if !work.well_formed() {
            return Err(State(
                "The record size is not supported or the dataset name is too long for its copy.",
            ));
        }
        let Some((parent, _)) = name.rsplit_once('/').filter(|_| name != grant) else {
            return Err(State(
                "The root of a pool or of the subtree open for changes cannot be replaced.",
            ));
        };
        if listed.keys().any(|n| n != name && in_subtree(n, name)) {
            return Err(State("The dataset has children, which cannot move along."));
        }
        if listed.contains_key(&work.copy()) || listed.contains_key(&work.original()) {
            return Err(State(
                "A dataset with the name of the copy (-new) or of the kept original (-old) exists. Destroy or rename it first.",
            ));
        }
        if source.value("recordsize") == Some(size) {
            return Err(State(
                "The dataset already has this record size. Existing files can still differ, but Zino cannot tell.",
            ));
        }
        let parent = all(parent).await?;
        let root = |of: &AllProperties| of.value("encryptionroot").unwrap_or("-").to_owned();
        if root(&source) != root(&parent) {
            return Err(State(
                "The dataset has an encryption key of its own. The copy would need the same.",
            ));
        }
        if !source
            .value("mountpoint")
            .is_some_and(|at| at.starts_with('/'))
        {
            return Err(State(
                "OpenZFS does not manage where the dataset is mounted.",
            ));
        }
        if ["reservation", "refreservation"]
            .iter()
            .any(|name| source.set_here(name).is_some_and(|value| value != "0"))
        {
            return Err(State(
                "Remove the reservation first. Otherwise the original keeps it.",
            ));
        }
        if source.bytes("referenced") > parent.bytes("available") {
            return Err(State("The pool has too little space for a second copy."));
        }
        if !matches!(read(Query::Rsync).await, Run::Success { .. }) {
            return Err(State("Copying needs rsync. Install it on this host."));
        }
        Ok(PlannedFiles { work, source })
    }
}

impl PlannedFiles {
    pub fn mountpoint(&self) -> &str {
        self.source.value("mountpoint").unwrap_or_default()
    }

    /// Whether OpenZFS shares the dataset. Unmounting ends that, and mounting does not bring it
    /// back.
    pub fn shared(&self) -> bool {
        SHARES
            .iter()
            .any(|share| self.source.value(share).is_some_and(|value| value != "off"))
    }

    /// Create the copy with everything set on the original, mounted at `at` only by hand.
    pub fn create(&self, at: &str) -> Vec<String> {
        let FileAction::Recordsize(size) = &self.work.action else {
            return Vec::new();
        };
        let mut args = args(&["create", "-o", "canmount=noauto"]);
        let mut option = |assignment| args.extend(["-o".to_owned(), assignment]);
        option(set("mountpoint", at));
        option(set("recordsize", size));
        for name in AT_CREATION {
            if let Some(value) = self.source.value(name) {
                option(set(name, value));
            }
        }
        for (name, value) in self.source.local() {
            if !NOT_COPIED.contains(&name) && !SHARES.contains(&name) {
                option(set(name, value));
            }
        }
        args.extend(["--".into(), self.work.copy()]);
        args
    }

    /// Default quotas, which have no source and cannot be told from inherited values.
    pub fn default_quotas(&self) -> Option<Vec<String>> {
        let mut args = args(&["set", "--"]);
        args.extend(
            self.source
                .default_quotas()
                .map(|(name, value)| set(name, value)),
        );
        (args.len() > 2).then(|| {
            args.push(self.work.copy());
            args
        })
    }

    /// Put the copy, which has the original's name by now, in the original's place.
    pub fn settle(&self) -> Vec<Vec<String>> {
        let name = &self.work.dataset.name;
        let mountpoint = match self.source.set_here("mountpoint") {
            Some(at) => args(&["set", "--", &set("mountpoint", at), name]),
            None => args(&["inherit", "--", "mountpoint", name]),
        };
        let shares = SHARES.iter().filter_map(|share| {
            let value = self.source.set_here(share)?;
            Some(args(&["set", "--", &set(share, value), name]))
        });
        [mountpoint, self.canmount()]
            .into_iter()
            .chain(shares)
            .collect()
    }

    /// Set `canmount` of the dataset with the original name as it was.
    pub fn canmount(&self) -> Vec<String> {
        let value = self.source.value("canmount").unwrap_or("on");
        args(&[
            "set",
            "--",
            &set("canmount", value),
            &self.work.dataset.name,
        ])
    }
}

impl AllProperties {
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(|p| p.value.as_str())
    }

    pub fn bytes(&self, name: &str) -> Option<u64> {
        self.value(name)?.parse().ok()
    }

    /// The value of `name` if it is set on this dataset itself.
    fn set_here(&self, name: &str) -> Option<&str> {
        self.values
            .get(name)
            .filter(|p| matches!(p.source, Source::Local | Source::Received))
            .map(|p| p.value.as_str())
    }

    fn values(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values
            .iter()
            .map(|(name, p)| (name.as_str(), p.value.as_str()))
    }

    fn local(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values()
            .filter(|(name, _)| self.set_here(name).is_some())
    }

    fn default_quotas(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values().filter(|(name, value)| {
            name.starts_with("default") && name.ends_with("quota") && *value != "0"
        })
    }

    /// Inherited paths and record sizes can also change without a local override.
    pub fn same_settings(&self, now: &Self) -> bool {
        self.value("mountpoint") == now.value("mountpoint")
            && self.value("recordsize") == now.value("recordsize")
            && self.settings().eq(now.settings())
    }

    /// What an operator set here. The remount hides the source of `readonly`.
    fn settings(&self) -> impl Iterator<Item = (&str, &str)> {
        let local = self.local().filter(|(name, _)| *name != "readonly");
        local.chain(self.default_quotas())
    }
}

/// How far a job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStep {
    Preparing,
    Rewriting,
    ChangingPermissions,
    Copying,
    Comparing,
    /// Programs still use the original.
    Waiting,
    Swapping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum JobResult {
    Done,
    Stopped,
    Failed(crate::reason::Reason),
    /// The helper was gone when the work ended.
    Unknown,
}

/// Work on files that goes on after the request which started it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    /// Milliseconds since the epoch at the start; only one job runs at a time.
    pub id: u64,
    pub work: FileWork,
    /// The account whose `serve` started it.
    pub uid: u32,
    /// Who did, as that `serve` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    pub step: JobStep,
    /// Files and directories with new permissions, and those that kept theirs after an error.
    #[serde(default)]
    pub changed: u64,
    #[serde(default)]
    pub failed: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<JobResult>,
    /// What the command said that failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeText>,
    /// Unix seconds, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewriting_needs_both_parts_of_openzfs() {
        let versions = |tools: &str, module: &str| Versions {
            userland: Ok(format!("zfs-{tools}")),
            module: Ok(format!("zfs-kmod-{module}")),
        };
        assert!(can_rewrite(&versions("2.3.4", "2.3.4-1")));
        assert!(can_rewrite(&versions("2.4.0-pve1", "2.10.1")));
        assert!(!can_rewrite(&versions("2.3.4", "2.3.3")));
        assert!(!can_rewrite(&versions("2.2.9-0ubuntu3", "2.4.0")));
        assert!(!can_rewrite(&versions("2.4", "2.4")));
    }

    #[test]
    fn birth_times_are_kept_if_the_pool_itself_has_the_feature() {
        let pool = |name: &str, state: &str| PoolFeatures {
            name: name.into(),
            compatibility: None,
            readonly: None,
            flags: BTreeMap::from([(PHYSICAL_REWRITE.into(), state.into())]),
            health: "ONLINE".into(),
            bootfs: None,
            checkpoint: false,
        };
        for (state, kept) in [("enabled", true), ("active", true), ("disabled", false)] {
            let other = if kept { "disabled" } else { "active" };
            let pools = BTreeMap::from([(1, pool("backup", other)), (2, pool("tank", state))]);
            assert_eq!(keeps_birth_times(&pools, "tank/media"), kept, "{state}");
            assert!(!keeps_birth_times(&pools, "rack/media"));
        }
    }

    #[test]
    fn work_on_files_needs_valid_names_and_a_supported_record_size() {
        let work = |name: &str, action| {
            let dataset = Target {
                name: name.into(),
                guid: "7".into(),
            };
            FileWork {
                dataset,
                copy_from: matches!(action, FileAction::Recordsize(_)).then_some(131072),
                action,
                physical: false,
            }
            .well_formed()
        };
        let size = |size: &str| FileAction::Recordsize(size.into());
        let long = format!("tank/{}", "x".repeat(250));
        assert!(work("tank/media", FileAction::Rewrite));
        assert!(work(&long, FileAction::Rewrite));
        assert!(!work("tank//media", FileAction::Rewrite));
        assert!(work("tank/media", size("1048576")));
        assert!(!work("tank/media", size("1M")));
        // Its copy has a longer name.
        assert!(!work(&long, size("1048576")));
    }
}
