//! The NFS server itself: its versions and threads, who is connected, and changes to Zino's own
//! file with its settings.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use super::plan::{HEADER, NfsRestart};
use super::{Files, Refused};

pub const NFS_CONF: &str = "/etc/nfs.conf";
pub const NFS_CONF_DIR: &str = "/etc/nfs.conf.d";
/// The only file in which Zino sets up the NFS server (ADR 0005).
pub const OWN_NFS_CONF: &str = "/etc/nfs.conf.d/zino.conf";
/// What the kernel shows of the running server. Most of it is for root only.
pub const NFSD_DIR: &str = "/proc/fs/nfsd";
/// More than this only costs memory.
pub const MAX_THREADS: u32 = 1024;
/// So many clients with names of this length fit into one answer of the helper.
pub const MAX_CLIENTS: usize = 200;
const MAX_NAME: usize = 100;

/// A version that the server can offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum NfsVersion {
    #[serde(rename = "3")]
    V3,
    #[serde(rename = "4.0")]
    V4_0,
    #[serde(rename = "4.1")]
    V4_1,
    #[serde(rename = "4.2")]
    V4_2,
}

impl NfsVersion {
    pub const ALL: [Self; 4] = [Self::V3, Self::V4_0, Self::V4_1, Self::V4_2];

    /// Its name in `nfs.conf`.
    pub fn key(self) -> &'static str {
        match self {
            Self::V3 => "vers3",
            Self::V4_0 => "vers4.0",
            Self::V4_1 => "vers4.1",
            Self::V4_2 => "vers4.2",
        }
    }

    pub fn number(self) -> &'static str {
        &self.key()["vers".len()..]
    }
}

const THREADS: &str = "threads";
/// Turns off the versions from 4.0 on that have no setting of their own. Zino only reads it.
const ALL_OF_4: &str = "vers4";

/// Everything that Zino sets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NfsSettings {
    pub threads: u32,
    pub versions: BTreeSet<NfsVersion>,
}

impl NfsSettings {
    /// What the kernel says in `versions` and `threads` below `/proc/fs/nfsd`.
    pub fn running(versions: &str, threads: &str) -> Option<Self> {
        let words: BTreeSet<_> = versions.split_ascii_whitespace().collect();
        let known = |word: &&str| word.starts_with(['+', '-']);
        if words.is_empty() || !words.iter().all(known) {
            return None;
        }
        let on = |version: &NfsVersion| match version {
            // It names 4.0 only when that is off.
            NfsVersion::V4_0 => words.contains("+4") && !words.contains("-4.0"),
            other => words.contains(format!("+{}", other.number()).as_str()),
        };
        Some(Self {
            threads: threads.trim_ascii().parse().ok()?,
            versions: NfsVersion::ALL.into_iter().filter(on).collect(),
        })
    }

    /// Each setting by its name in the file.
    pub fn values(&self) -> [(&'static str, String); 5] {
        let version = |version: NfsVersion| {
            let on = self.versions.contains(&version);
            (version.key(), if on { "y" } else { "n" }.to_owned())
        };
        let [v3, v4_0, v4_1, v4_2] = NfsVersion::ALL.map(version);
        [(THREADS, self.threads.to_string()), v3, v4_0, v4_1, v4_2]
    }

    /// The whole file.
    pub fn write(&self) -> String {
        let lines = self.values().map(|(key, value)| format!("{key}={value}\n"));
        format!("{HEADER}[nfsd]\n{}", lines.concat())
    }

    /// These settings with what the files say about them.
    pub fn with(mut self, configured: &Configured) -> Self {
        if let Some(threads) = configured.0.get(THREADS).and_then(|v| number(&v.text)) {
            self.threads = threads;
        }
        for version in NfsVersion::ALL {
            match configured.0.get(version.key()).and_then(|v| flag(&v.text)) {
                Some(true) => self.versions.insert(version),
                Some(false) => self.versions.remove(&version),
                None => false,
            };
        }
        self
    }

    fn check(&self) -> Result<(), String> {
        if self.versions.is_empty() {
            return Err("Leave at least one version on.".into());
        }
        if !(1..=MAX_THREADS).contains(&self.threads) {
            return Err(format!("Choose between 1 and {MAX_THREADS} threads."));
        }
        Ok(())
    }
}

/// A value and the file it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Value {
    text: String,
    file: String,
}

/// What files say about the settings of [`NfsSettings`]. The last file wins.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Configured(BTreeMap<String, Value>);

impl Configured {
    pub fn read<'a>(files: impl IntoIterator<Item = &'a (String, String)>) -> Self {
        let mut found = Self::each(files);
        // It only decides about versions that no file names.
        let all = found.0.remove(ALL_OF_4);
        if let Some(all) = all.filter(|value| flag(&value.text) == Some(false)) {
            for version in &NfsVersion::ALL[1..] {
                let value = found.0.entry(version.key().into());
                value.or_insert_with(|| all.clone());
            }
        }
        found
    }

    fn each<'a>(files: impl IntoIterator<Item = &'a (String, String)>) -> Self {
        let mut found = BTreeMap::new();
        for (file, text) in files {
            for (key, text) in entries(text) {
                let file = file.clone();
                found.insert(key, Value { text, file });
            }
        }
        Self(found)
    }

    /// The file that decides about `key`, if any does.
    pub fn file(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(|value| value.file.as_str())
    }

    /// The first setting for which the files want something else, and which file does.
    fn against(&self, settings: &NfsSettings) -> Option<(&'static str, &str)> {
        settings.values().into_iter().find_map(|(key, wanted)| {
            let value = self.0.get(key)?;
            let same = match key {
                THREADS => number(&value.text) == Some(settings.threads),
                _ => flag(&value.text) == flag(&wanted),
            };
            (!same).then_some((key, value.file.as_str()))
        })
    }

    /// Whether the files allow `settings`. What they leave out, they allow.
    pub fn allows(&self, settings: &NfsSettings) -> bool {
        self.against(settings).is_none()
    }
}

/// The settings in `[nfsd]`, whose names do not depend on the case.
fn entries(text: &str) -> impl Iterator<Item = (String, String)> {
    let mut inside = false;
    text.lines().filter_map(move |line| {
        let line = line.trim_ascii();
        if let Some(section) = line.strip_prefix('[') {
            let name = section.split(']').next().unwrap_or_default();
            inside = name.trim_ascii().eq_ignore_ascii_case("nfsd");
            return None;
        }
        let (key, value) = line.split_once('=').filter(|_| inside)?;
        let quoted = |text: &str| {
            let text = text.strip_prefix('"')?.strip_suffix('"')?;
            Some(text.to_owned())
        };
        // No value of these holds one, so it starts a comment.
        let value = value.split('#').next().unwrap_or_default().trim_ascii();
        let key = key.trim_ascii().to_ascii_lowercase();
        let known = key == THREADS || key.starts_with("vers");
        known.then(|| (key, quoted(value).unwrap_or_else(|| value.into())))
    })
}

fn number(text: &str) -> Option<u32> {
    text.parse().ok()
}

fn flag(text: &str) -> Option<bool> {
    match text.to_ascii_lowercase().as_str() {
        "1" | "t" | "true" | "y" | "yes" | "on" => Some(true),
        "0" | "f" | "false" | "n" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// The settings in Zino's own file, or `None` if it holds anything that Zino does not write.
/// `Some(None)` means that there is no such file.
pub fn own_settings(files: &[(String, String)]) -> Option<Option<NfsSettings>> {
    let Some(own) = files.iter().find(|(path, _)| path == OWN_NFS_CONF) else {
        return Some(None);
    };
    if own.1.is_empty() {
        return Some(None);
    }
    let configured = Configured::read([own]);
    let none = NfsSettings {
        threads: 0,
        versions: BTreeSet::new(),
    };
    let settings = none.with(&configured);
    (settings.check().is_ok() && settings.write() == own.1).then_some(Some(settings))
}

/// A client with NFS 4. The server keeps no list of those with NFS 3.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NfsClient {
    pub address: IpAddr,
    /// The 2 of NFS 4.2.
    pub minor: u32,
    /// What the client calls itself.
    pub name: String,
}

impl NfsClient {
    /// The file `info` of a client below `/proc/fs/nfsd/clients`. `None` for one that is not
    /// connected, or whose address or version is missing.
    pub fn parse(info: &str) -> Option<Self> {
        let field = |name: &str| {
            info.lines().find_map(|line| {
                let value = line.strip_prefix(name)?.strip_prefix(": ")?;
                let quoted = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
                Some(quoted.unwrap_or(value))
            })
        };
        // One that said nothing for a while is kept in case it returns.
        if field("status").is_some_and(|status| status != "confirmed") {
            return None;
        }
        let (host, _port) = field("address")?.rsplit_once(':')?;
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let host = host.split('%').next()?;
        let name = field("name").unwrap_or_default().chars();
        let printable = name.filter(|c| *c == ' ' || c.is_ascii_graphic());
        Some(Self {
            address: host.parse::<IpAddr>().ok()?.to_canonical(),
            minor: field("minor version")?.parse().ok()?,
            name: printable.take(MAX_NAME).collect(),
        })
    }
}

/// The running server as only root sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NfsServer {
    pub settings: NfsSettings,
    pub clients: BTreeSet<NfsClient>,
    /// Whether there are more than [`MAX_CLIENTS`].
    pub more: bool,
}

/// New settings, and the restart without which they do not count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NfsSettingsPlan {
    /// What the server runs with.
    pub before: NfsSettings,
    pub after: NfsSettings,
    pub restart: NfsRestart,
}

impl NfsSettingsPlan {
    pub fn inspect(
        files: &Files,
        running: &NfsSettings,
        wanted: NfsSettings,
    ) -> Result<Self, Refused> {
        wanted.check().map_err(Refused::Wanted)?;
        let restart = NfsRestart::inspect(files).map_err(Refused::Read)?;
        let restart =
            restart.ok_or_else(|| Refused::Wanted("The NFS server is not running.".into()))?;
        let saved = files.nfs_conf.as_deref().map_err(|e| Refused::Read(*e))?;
        own_settings(saved).ok_or(Refused::Foreign)?;
        let later = saved
            .iter()
            .filter(|(path, _)| path.as_str() > OWN_NFS_CONF);
        if let Some((key, file)) = Configured::each(later).against(&wanted) {
            return Err(Refused::Wanted(format!(
                "{file} sets {key}, and its value counts instead of Zino's. Change it there."
            )));
        }
        if *running == wanted && Configured::read(saved).allows(&wanted) {
            return Err(Refused::Unchanged);
        }
        Ok(Self {
            before: running.clone(),
            after: wanted,
            restart,
        })
    }
}
