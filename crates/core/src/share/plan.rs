//! Changes to Zino's own exports, planned from one reading of the files, the server and the
//! filesystems. The helper plans again as root and compares (ADR 0033).

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use super::nfs::{self, Client, parse};
use super::smb::sections;
use super::{Access, Files, OWN_EXPORTS, Origin, State, place};
use crate::change::Target;
use crate::dataset::{Dataset, Sharing, mounted_below};
use crate::format::quote;
use crate::zpool::ReadError;

pub(crate) const HEADER: &str =
    "# Written by Zino. It does not touch this file after a change by hand.\n";

/// One filesystem for one or more clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Export {
    pub path: String,
    pub clients: Vec<Access>,
    /// Answer before the data is on disk.
    pub asynchronous: bool,
    /// Root on a client is root here.
    pub trust_root: bool,
    /// Offer the filesystems mounted below as well.
    pub descendants: bool,
}

impl Export {
    /// Its line in the file.
    pub fn line(&self) -> String {
        let options = format!(
            "{},{},sec=sys,no_subtree_check,mountpoint{}",
            if self.asynchronous { "async" } else { "sync" },
            if self.trust_root {
                "no_root_squash"
            } else {
                "root_squash"
            },
            if self.descendants { ",crossmnt" } else { "" },
        );
        let clients = self.clients.iter().map(|client| {
            let access = if client.write { "rw" } else { "ro" };
            format!(" {}({access},{options})", client.who)
        });
        let clients: String = clients.collect();
        format!("{}{clients}", self.path.replace(' ', "\\040"))
    }

    /// Whether any client may write.
    pub fn writable(&self) -> bool {
        self.clients.iter().any(|client| client.write)
    }

    fn check(&self) -> Result<(), String> {
        if !shareable(&self.path) {
            return Err(format!(
                "The mountpoint {} contains characters that an export cannot hold.",
                self.path.escape_debug()
            ));
        }
        if self.clients.is_empty() {
            return Err("Name at least one host or network.".into());
        }
        let mut seen = BTreeSet::new();
        for client in &self.clients {
            check_client(&client.who)?;
            if !seen.insert(client.who.as_str()) {
                return Err(format!("{} is listed twice.", client.who));
            }
        }
        Ok(())
    }
}

/// Whether a file for shares can hold this path without a special meaning.
pub(crate) fn shareable(path: &str) -> bool {
    path.starts_with('/')
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '\\' | '%' | '#'))
}

/// One spelling for each host or network, so that the server lists what was saved.
fn check_client(who: &str) -> Result<(), String> {
    if who == "*" {
        return Ok(());
    }
    let (host, prefix) = match who.split_once('/') {
        Some((host, prefix)) => (host, Some(prefix)),
        None => (who, None),
    };
    if let Ok(address) = host.parse::<IpAddr>() {
        let Some(prefix) = prefix else {
            return match address.to_string() {
                plain if plain == who => Ok(()),
                plain => Err(format!("Write {plain} instead of {who}.")),
            };
        };
        let network = prefix.parse().ok().and_then(|bits| network(address, bits));
        return match network {
            Some(network) if network == who => Ok(()),
            Some(network) => Err(format!("The network of {who} is {network}.")),
            None => Err(format!("{who} has no valid prefix length.")),
        };
    }
    let name = who.strip_prefix("*.").unwrap_or(who);
    let label = |label: &str| {
        !label.is_empty()
            && !label.starts_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    // `10.0.0.300` is a mistyped address, not a name.
    let number = |label: &str| label.bytes().all(|b| b.is_ascii_digit());
    if name.len() <= 253
        && name.split('.').all(label)
        && !name.rsplit('.').next().is_some_and(number)
    {
        Ok(())
    } else {
        Err(format!(
            "{} is not an address, a network or a host name.",
            who.escape_debug()
        ))
    }
}

/// The network with this prefix length that holds `address`. A prefix of 0 is written `*`.
fn network(address: IpAddr, bits: u32) -> Option<String> {
    let base = match address {
        IpAddr::V4(v4) if (1..=32).contains(&bits) => {
            IpAddr::from((v4.to_bits() & (u32::MAX << (32 - bits))).to_be_bytes())
        }
        IpAddr::V6(v6) if (1..=128).contains(&bits) => {
            IpAddr::from((v6.to_bits() & (u128::MAX << (128 - bits))).to_be_bytes())
        }
        _ => return None,
    };
    Some(format!("{base}/{bits}"))
}

/// The whole file.
pub fn write_exports(exports: &[Export]) -> String {
    let lines = exports.iter().map(|export| export.line() + "\n");
    std::iter::once(HEADER.to_owned()).chain(lines).collect()
}

/// The exports of Zino's file, or `None` if it holds anything that Zino does not write.
pub fn own_exports(files: &[(String, String)]) -> Option<Vec<Export>> {
    let Some((_, text)) = files.iter().find(|(path, _)| path == OWN_EXPORTS) else {
        return Some(Vec::new());
    };
    if text.is_empty() {
        return Some(Vec::new());
    }
    let exports = parse(text).into_iter().map(|(path, clients)| {
        let options = &clients.first()?.options;
        Some(Export {
            asynchronous: !options.sync,
            trust_root: !options.root_squash,
            descendants: options.descendants,
            clients: clients
                .iter()
                .map(|client| Access {
                    who: client.host.clone(),
                    write: client.options.write,
                })
                .collect(),
            path,
        })
    });
    let exports: Vec<_> = exports.collect::<Option<_>>()?;
    let sound = exports.iter().all(|export| export.check().is_ok())
        && exports.is_sorted_by(|a, b| a.path < b.path)
        && write_exports(&exports) == *text;
    sound.then_some(exports)
}

/// What a plan is made from.
pub struct Reading<'a> {
    pub files: &'a Files,
    pub datasets: &'a BTreeMap<String, Dataset>,
    pub native: &'a BTreeMap<String, Sharing>,
}

/// An export as someone wants it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub export: Export,
    /// Let `setuid` programs and device files work here. It only counts if clients may write.
    pub programs: bool,
}

impl From<Export> for Offer {
    fn from(export: Export) -> Self {
        Self {
            export,
            programs: false,
        }
    }
}

/// Wanted exports by path; `None` removes one.
pub type Changes = BTreeMap<String, Option<Offer>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportPlan {
    revision: u64,
    /// Every export of Zino's file, sorted by path.
    pub before: Vec<Export>,
    pub after: Vec<Export>,
    /// The filesystems at the changed paths. One that is gone can only lose its export.
    pub datasets: BTreeMap<String, Target>,
    /// Whether programs and devices were asked for, by changed path that clients may write to.
    pub programs: BTreeMap<String, bool>,
    /// The filesystems whose `setuid` and `devices` change first, and to what.
    pub settings: BTreeMap<String, bool>,
    /// Exports of other files that become active too, because the server loads every file.
    pub activated: Vec<String>,
    /// Exports in use that no file holds, and which end for the same reason.
    pub ended: Vec<String>,
}

/// Why there is no plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    Read(ReadError),
    /// Zino's file was changed by hand.
    Foreign,
    /// Nothing differs from the saved exports.
    Unchanged,
    /// Samba does not read Zino's file.
    NotIncluded,
    /// What is wanted is not possible, and why.
    Wanted(String),
}

impl ExportPlan {
    pub fn inspect(reading: &Reading<'_>, changes: &Changes) -> Result<Self, Refused> {
        let saved = reading
            .files
            .exports
            .as_deref()
            .map_err(|e| Refused::Read(*e))?;
        let active = reading
            .files
            .active
            .as_deref()
            .map_err(|e| Refused::Read(*e))?;
        let before = own_exports(saved).ok_or(Refused::Foreign)?;
        let mut after: BTreeMap<_, _> =
            before.iter().map(|e| (e.path.clone(), e.clone())).collect();
        let mut datasets = BTreeMap::new();
        let mut programs = BTreeMap::new();
        let mut settings = BTreeMap::new();
        let mut wishes = BTreeMap::new();
        for (path, wanted) in changes {
            let at = filesystem(reading, path);
            let names = match (wanted, at) {
                (Some(offer), Some((name, true))) => written(reading, &offer.export, name),
                _ => Vec::new(),
            };
            let on = wanted.as_ref().is_some_and(|offer| offer.programs);
            for name in &names {
                if wishes.insert(*name, on) == Some(!on) {
                    return Err(Refused::Wanted(format!(
                        "Two exports offer {name}, and only one of them allows setuid programs and device files."
                    )));
                }
            }
            let unsettled = |name: &&str| !settled(reading.native, name, on);
            let needed: Vec<_> = names.into_iter().filter(unsettled).collect();
            let old = after.get(path);
            if old == wanted.as_ref().map(|offer| &offer.export) && needed.is_empty() {
                continue;
            }
            match wanted {
                Some(Offer { export, .. }) => {
                    if export.path != *path {
                        return Err(Refused::Wanted("The export names another path.".into()));
                    }
                    export.check().map_err(Refused::Wanted)?;
                    let (name, _) = at
                        .filter(|(_, mounted)| *mounted)
                        .ok_or_else(|| Refused::Wanted(unmounted(reading, path)))?;
                    free(reading, saved, name, path)?;
                    after.insert(path.clone(), export.clone());
                    if export.writable() {
                        programs.insert(path.clone(), on);
                    }
                    settings.extend(needed.into_iter().map(|name| (name.to_owned(), on)));
                }
                None => {
                    after.remove(path);
                }
            }
            if let Some((name, _)) = at {
                let target = Target {
                    name: name.into(),
                    guid: reading.datasets[name].guid.to_string(),
                };
                datasets.insert(path.clone(), target);
            }
        }
        let after: Vec<_> = after.into_values().collect();
        if after == before && settings.is_empty() {
            return Err(Refused::Unchanged);
        }
        let (activated, ended) = match reading.files.nfsd_runs {
            true => loaded(saved, active, false),
            // It loads every file when it starts, whatever happens now.
            false => Default::default(),
        };
        Ok(Self {
            revision: revision(saved, active),
            before,
            after,
            datasets,
            programs,
            settings,
            activated,
            ended,
        })
    }

    /// What was asked for, to plan it again.
    pub fn changes(&self) -> Changes {
        let find = |exports: &[Export], path: &str| {
            exports.iter().find(|export| export.path == path).cloned()
        };
        let paths = self.before.iter().chain(&self.after).map(|e| &e.path);
        let offer = |path: &String| {
            let export = find(&self.after, path)?;
            let programs = self.programs.get(path) == Some(&true);
            Some(Offer { export, programs })
        };
        paths
            .filter(|path| {
                self.programs.contains_key(*path)
                    || find(&self.before, path) != find(&self.after, path)
            })
            .map(|path| (path.clone(), offer(path)))
            .collect()
    }

    /// The arguments for `zfs` that bring `settings` about.
    pub fn commands(&self) -> Vec<Vec<String>> {
        let command = |on: bool| {
            let names = self.settings.iter().filter(|(_, wanted)| **wanted == on);
            let names: Vec<_> = names.map(|(name, _)| name.clone()).collect();
            let value = if on { "on" } else { "off" };
            let set = ["set".into(), "--".into()];
            let set = set
                .into_iter()
                .chain(PROGRAMS.map(|p| format!("{p}={value}")));
            (!names.is_empty()).then(|| set.chain(names).collect())
        };
        [false, true].into_iter().filter_map(command).collect()
    }

    /// Whether `native` shows every one of `settings`.
    pub fn settled(&self, native: &BTreeMap<String, Sharing>) -> bool {
        let mut settings = self.settings.iter();
        settings.all(|(name, on)| settled(native, name, *on))
    }

    /// The clients that the server does not offer as planned, and those that should be gone.
    /// One that was missing in `former` and that nobody changed is none of this plan's business.
    pub fn refused(&self, former: &Files, files: &Files) -> Result<Vec<String>, ReadError> {
        let saved = files.exports.as_ref().map_err(|error| *error)?;
        let saved: Vec<_> = saved.iter().flat_map(|(_, text)| parse(text)).collect();
        let active = parse(files.active.as_ref().map_err(|error| *error)?);
        let earlier = parse(former.active.as_ref().map_err(|error| *error)?);
        let changes = self.changes();
        let name = |path: &str, client: &Client| format!("{path} for {}", client.host);
        let mut wrong = Vec::new();
        for (path, client) in clients(&self.after) {
            if !changes.contains_key(&path) && nfs::offered(&earlier, &path, &client).is_none() {
                continue;
            }
            if nfs::offered(&active, &path, &client) != Some(true) {
                wrong.push(name(&path, &client));
            }
        }
        for (path, client) in clients(&self.before) {
            let offered = |exports| nfs::offered(exports, &path, &client).is_some();
            if offered(&active) && !offered(&saved) {
                wrong.push(name(&path, &client));
            }
        }
        Ok(wrong)
    }

    /// Whether Zino's file and what the server offers at these paths are as in `former` again.
    pub fn restored(&self, former: &Files, now: &Files) -> bool {
        let own = |files: &Files| {
            let files = files.exports.as_ref().ok()?;
            let own = files.iter().find(|(path, _)| path == OWN_EXPORTS);
            Some(own.map(|(_, text)| text.clone()))
        };
        let paths: BTreeSet<_> = self
            .before
            .iter()
            .chain(&self.after)
            .map(|e| &e.path)
            .collect();
        let active = |files: &Files| {
            let active = nfs::flat(parse(files.active.as_ref().ok()?));
            let here = active.into_iter().filter(|(path, _)| paths.contains(path));
            Some(here.collect::<Vec<_>>())
        };
        let (Some(old_file), Some(new_file)) = (own(former), own(now)) else {
            return false;
        };
        let (Some(old), Some(new)) = (active(former), active(now)) else {
            return false;
        };
        // Loading the former file can also activate what was only saved in it before.
        let saved = clients(&self.before);
        old_file == new_file
            && old.iter().all(|entry| new.contains(entry))
            && new.iter().all(|(path, client)| {
                let same = |(at, known): &(String, Client)| {
                    at == path && nfs::same_host(client, known) && client.options == known.options
                };
                old.iter().chain(&saved).any(same)
            })
    }

    /// Removed (`-`) and added (`+`) lines of the file.
    pub fn difference(&self) -> Vec<String> {
        let lines = |exports: &[Export]| -> BTreeMap<String, String> {
            let lines = exports.iter().map(|e| (e.path.clone(), e.line()));
            lines.collect()
        };
        let (before, after) = (lines(&self.before), lines(&self.after));
        let mut difference = Vec::new();
        let changed = |path: &&String| before.get(*path) != after.get(*path);
        for path in self.changes().keys().filter(changed) {
            difference.extend(before.get(path).map(|line| format!("- {line}")));
            difference.extend(after.get(path).map(|line| format!("+ {line}")));
        }
        difference
    }
}

/// What decides whether files of clients can carry rights on this host.
const PROGRAMS: [&str; 2] = ["setuid", "devices"];

/// The filesystem at `name` and those offered below it, if clients may write to them.
fn written<'a>(reading: &Reading<'a>, export: &Export, name: &'a str) -> Vec<&'a str> {
    if !export.writable() {
        return Vec::new();
    }
    let below = match export.descendants {
        true => mounted_below(reading.datasets, &export.path),
        false => Vec::new(),
    };
    std::iter::once(name).chain(below).collect()
}

/// Whether files of clients carry rights in `dataset` exactly if `programs`.
fn settled(native: &BTreeMap<String, Sharing>, dataset: &str, programs: bool) -> bool {
    native.get(dataset).is_some_and(|now| match programs {
        true => now.programs,
        false => now.protected,
    })
}

/// A restart of the NFS server, which loads every file with exports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NfsRestart {
    revision: u64,
    /// Exports that become active, and those that end because no file defines them.
    pub activated: Vec<String>,
    pub ended: Vec<String>,
}

impl NfsRestart {
    /// The unit of the kernel's server. Debian's `nfs-kernel-server` is another name for it.
    pub const ARGS: [&str; 2] = ["restart", "nfs-server"];

    /// `None` if the server does not run: starting it is another decision.
    pub fn inspect(files: &Files) -> Result<Option<Self>, ReadError> {
        if !files.nfsd_runs {
            return Ok(None);
        }
        let saved = files.exports.as_deref().map_err(|error| *error)?;
        let active = files.active.as_deref().map_err(|error| *error)?;
        let (activated, ended) = loaded(saved, active, true);
        Ok(Some(Self {
            revision: revision(saved, active),
            activated,
            ended,
        }))
    }
}

/// Every client of these exports, read as the server reads their lines.
fn clients(exports: &[Export]) -> Vec<(String, Client)> {
    let lines = exports.iter().flat_map(|export| parse(&export.line()));
    nfs::flat(lines.collect())
}

pub(super) fn unmounted(reading: &Reading<'_>, path: &str) -> String {
    let why = format!("No filesystem is mounted at {path}.");
    match filesystem(reading, path) {
        Some((name, _)) => format!(
            "{why} Mount {name} there first with `zfs mount {}` as root.",
            quote(name)
        ),
        None => why,
    }
}

/// The filesystem that OpenZFS mounts exactly there. Of several the mounted one counts.
pub(super) fn filesystem<'a>(reading: &Reading<'a>, path: &str) -> Option<(&'a str, bool)> {
    let at = |(name, dataset): (&'a String, &'a Dataset)| {
        let (at, mounted) = place(dataset)?;
        (at == path).then_some((name.as_str(), mounted))
    };
    let there = reading.datasets.iter().filter_map(at);
    there.max_by_key(|(_, mounted)| *mounted)
}

/// Two definitions of one export would depend on their order.
fn free(
    reading: &Reading<'_>,
    saved: &[(String, String)],
    name: &str,
    path: &str,
) -> Result<(), Refused> {
    if reading.native.get(name).is_some_and(|s| s.nfs != "off") {
        return Err(Refused::Wanted(format!(
            "OpenZFS already exports {name} through sharenfs. Turn that off first: zfs set sharenfs=off {name}"
        )));
    }
    let other = saved
        .iter()
        .find(|(file, text)| file != OWN_EXPORTS && parse(text).iter().any(|(at, _)| at == path));
    match other {
        Some((file, _)) => Err(Refused::Wanted(format!("{file} already exports {path}."))),
        None => Ok(()),
    }
}

/// Detect edits even to options Zino does not interpret, without forwarding file contents.
fn revision(saved: &[(String, String)], active: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    (saved, active).hash(&mut hash);
    hash.finish()
}

/// Exports that loading every file activates, and those that it ends. Without `own` only those
/// of others.
fn loaded(saved: &[(String, String)], active: &str, own: bool) -> (Vec<String>, Vec<String>) {
    let (mut activated, mut ended) = (Vec::new(), Vec::new());
    nfs::visit(saved, active, |path, clients, origin, file, state| {
        let description = || {
            let clients = clients.iter().map(nfs::Client::review).collect::<Vec<_>>();
            format!("{path} for {}", clients.join(", "))
        };
        match (origin, state, file) {
            (Origin::Managed | Origin::Edited, ..) if !own => {}
            (_, State::Inactive, Some(file)) => {
                activated.push(format!("{}, from {file}", description()));
            }
            (_, State::Unsaved, _) => ended.push(description()),
            _ => {}
        }
    });
    (activated, ended)
}

/// Whether a file of Zino shares what `dataset` holds. An unreadable file counts as a yes.
pub fn exported(files: &Files, datasets: &BTreeMap<String, Dataset>, dataset: &str) -> bool {
    let Some((path, _)) = datasets.get(dataset).and_then(place) else {
        return false;
    };
    let smb = match &files.own_shares {
        Ok(text) => sections(text).iter().any(|s| s.text("path") == path),
        Err(_) => true,
    };
    let nfs = match &files.exports {
        Ok(files) => files
            .iter()
            .filter(|(file, _)| file == OWN_EXPORTS)
            .any(|(_, text)| parse(text).iter().any(|(at, _)| at == path)),
        Err(_) => true,
    };
    smb || nfs
}
