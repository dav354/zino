//! Changes to Zino's own Samba shares, planned and compared like the exports (ADR 0033).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::plan::{HEADER, Reading, Refused, filesystem, shareable, unmounted};
use super::smb::{Section, key, sections};
use super::{Access, OWN_SHARES, Versions, words};
use crate::change::Target;
use crate::format::quote;
use crate::query::SMBCONTROL;
use crate::zpool::{Capture, ReadError};

/// Names with a meaning of their own in Samba or on Windows.
const RESERVED: [&str; 6] = ["global", "homes", "printers", "print$", "ipc$", "admin$"];

/// What macOS needs, in the order in which Samba wants the modules.
const MAC: &str = "catia fruit streams_xattr";
const MODULES: &str = "vfs objects";
/// Turns snapshots into former versions.
const VERSIONS: &str = "shadow_copy2";

/// One filesystem for one or more accounts and groups.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmbShare {
    pub name: String,
    pub path: String,
    /// A group starts with `@`.
    pub accounts: Vec<Access>,
    /// Whether clients without an account may write; `None` keeps them out.
    pub guests: Option<bool>,
    /// The snapshots that Windows shows as former versions.
    pub versions: Option<Versions>,
    /// Options for Mac clients, the same for all shares of Zino.
    pub mac: bool,
    /// The GiB that Time Machine may fill.
    pub time_machine: Option<u32>,
}

impl SmbShare {
    /// Its section in the file.
    pub fn text(&self) -> String {
        let list = |option: &str, wanted: fn(&Access) -> bool| {
            let names = self.accounts.iter().filter(|a| wanted(a));
            match names.map(|a| a.who.as_str()).collect::<Vec<_>>().join(" ") {
                none if none.is_empty() => none,
                names => format!("   {option} = {names}\n"),
            }
        };
        let access = match self.guests {
            None => list("valid users", |_| true),
            // Whoever gets in as a guest also gets in with an account.
            Some(_) => format!("   guest ok = yes\n{}", list("read list", |a| !a.write)),
        };
        // Otherwise a second writer could only read the files that the first one creates.
        format!(
            "[{}]\n   path = {path}\n   read only = {}\n{access}{}   \
             inherit permissions = yes\n   root preexec = /usr/bin/mountpoint -q '{path}'\n   root preexec close = yes\n{}",
            self.name,
            if self.guests == Some(true) {
                "no"
            } else {
                "yes"
            },
            list("write list", |a| a.write),
            self.modules(),
            path = self.path,
        )
    }

    fn modules(&self) -> String {
        let (mac, versions) = (self.mac.then_some(MAC), &self.versions);
        let modules = versions.as_ref().map(|_| VERSIONS).into_iter().chain(mac);
        let mut lines = match modules.collect::<Vec<_>>().join(" ") {
            none if none.is_empty() => return none,
            modules => vec![format!("vfs objects = {modules}")],
        };
        if let Some(Versions { format, local }) = versions {
            lines.push("shadow:snapdir = .zfs/snapshot".into());
            lines.push("shadow:sort = desc".into());
            lines.push(format!("shadow:format = {format}"));
            lines.extend(local.then(|| "shadow:localtime = yes".into()));
        }
        if self.mac {
            lines.push("fruit:metadata = stream".into());
        }
        if let Some(limit) = self.time_machine {
            lines.push("fruit:time machine = yes".into());
            lines.push(format!("fruit:time machine max size = {limit}G"));
        }
        lines.iter().map(|line| format!("   {line}\n")).collect()
    }

    /// The share that a section describes, whatever else it says.
    fn read(section: Section) -> Self {
        let guests = section.on("guest ok", false);
        let lists = [("read list", false), ("write list", true)];
        let listed = lists.into_iter().flat_map(|(list, write)| {
            let names = section.names(list).into_iter();
            names.map(move |who| Access { who, write })
        });
        let modules = section.names(MODULES);
        let has = |name: &str| modules.iter().any(|module| module == name);
        let limit = section.text("fruit:time machine max size");
        Self {
            path: section.text("path").into(),
            accounts: match guests {
                true => listed.collect(),
                false => section.access(),
            },
            guests: guests.then(|| !section.on("read only", true)),
            versions: has(VERSIONS).then(|| Versions {
                format: section.text("shadow:format").into(),
                local: section.on("shadow:localtime", false),
            }),
            mac: has("fruit"),
            time_machine: limit.strip_suffix('G').and_then(|gib| gib.parse().ok()),
            name: section.name,
        }
    }

    fn check(&self) -> Result<(), String> {
        check_name(&self.name)?;
        // The guard runs in a shell of root.
        if !shareable(&self.path) || self.path.contains('\'') || self.path.trim() != self.path {
            return Err(format!(
                "The mountpoint {} contains characters that a Samba share cannot hold.",
                self.path.escape_debug()
            ));
        }
        if self.accounts.is_empty() && self.guests.is_none() {
            return Err("Choose at least one account or group.".into());
        }
        if self.guests.is_some() && !self.accounts.is_sorted_by_key(|account| account.write) {
            return Err("With guests, readers come before writers.".into());
        }
        if let Some(versions) = &self.versions {
            versions.check()?;
        }
        if self.time_machine == Some(0) {
            return Err("The limit for Time Machine is a whole number of GiB from 1.".into());
        }
        if self.time_machine.is_some() && !self.mac {
            return Err(format!(
                "{} is a Time Machine target, which needs the options for Mac clients.",
                self.name
            ));
        }
        if self.time_machine.is_some() && !self.accounts.iter().any(|account| account.write) {
            return Err("Time Machine needs an account or group that may write.".into());
        }
        let mut seen = BTreeSet::new();
        for account in &self.accounts {
            check_account(&account.who)?;
            if !seen.insert(account.who.as_str()) {
                return Err(format!("{} is listed twice.", account.who));
            }
        }
        Ok(())
    }
}

fn check_name(name: &str) -> Result<(), String> {
    let special = |c: char| c.is_control() || r#"%<>*?|/\+=;:",[]"#.contains(c);
    if name.is_empty() || name.trim() != name || name.chars().count() > 80 {
        return Err("A share name has 1 to 80 characters and no space at either end.".into());
    }
    if name.contains(special) || name.starts_with(['#', '-']) {
        return Err(format!(
            "The share name {} contains a character that Samba does not allow.",
            name.escape_debug()
        ));
    }
    if RESERVED.contains(&key(name).as_str()) {
        return Err(format!("Samba itself uses the name {name}."));
    }
    Ok(())
}

/// A name that Samba reads as one account or group and nothing else.
pub(super) fn check_account(who: &str) -> Result<(), String> {
    let name = who.strip_prefix('@').unwrap_or(who);
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    if name.is_empty() || name.starts_with('-') || !name.chars().all(plain) {
        return Err(format!(
            "{} is not the name of an account or group that Zino can write for Samba.",
            who.escape_debug()
        ));
    }
    if who == "root" {
        return Err("root cannot use a share.".into());
    }
    Ok(())
}

/// The whole file.
pub fn write_shares(shares: &[SmbShare]) -> String {
    let sections = shares.iter().map(SmbShare::text);
    std::iter::once(HEADER.to_owned()).chain(sections).collect()
}

/// The shares of Zino's file, or `None` if it holds anything that Zino does not write.
pub fn own_shares(text: &str) -> Option<Vec<SmbShare>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    let shares: Vec<_> = sections(text).into_iter().map(SmbShare::read).collect();
    let sound = shares.iter().all(|share| share.check().is_ok())
        && alike(&shares)
        && shares.is_sorted_by(|a, b| key(&a.name) < key(&b.name))
        && write_shares(&shares) == text;
    sound.then_some(shares)
}

/// Whether all shares treat Mac clients alike. macOS mixes them up otherwise.
fn alike(shares: &[SmbShare]) -> bool {
    shares.windows(2).all(|pair| pair[0].mac == pair[1].mac)
}

/// Wanted shares by [`key`]; `None` removes one.
pub type SmbChanges = BTreeMap<String, Option<SmbShare>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmbPlan {
    /// Every share of Zino's file, sorted by name without its case.
    pub before: Vec<SmbShare>,
    pub after: Vec<SmbShare>,
    /// The filesystems at the paths of changed shares, before and after.
    pub datasets: BTreeMap<String, Target>,
}

impl SmbPlan {
    /// `samba` is what `testparm -s` prints now.
    pub fn inspect(
        reading: &Reading<'_>,
        samba: Result<&str, ReadError>,
        changes: &SmbChanges,
    ) -> Result<Self, Refused> {
        let own = reading.files.own_shares.as_deref();
        let before = own_shares(own.map_err(|e| Refused::Read(*e))?).ok_or(Refused::Foreign)?;
        let samba = samba.map_err(Refused::Read)?;
        if !includes_own(samba) {
            return Err(Refused::NotIncluded);
        }
        let effective = sections(samba);
        let mut after: BTreeMap<_, _> = before.iter().map(|s| (key(&s.name), s.clone())).collect();
        let mut datasets = BTreeMap::new();
        for (at, wanted) in changes {
            let old = after.get(at).cloned();
            if old == *wanted {
                continue;
            }
            match wanted {
                Some(share) => {
                    if key(&share.name) != *at {
                        return Err(Refused::Wanted("The share has another name.".into()));
                    }
                    share.check().map_err(Refused::Wanted)?;
                    let (dataset, _) = filesystem(reading, &share.path)
                        .filter(|(_, mounted)| *mounted)
                        .ok_or_else(|| Refused::Wanted(unmounted(reading, &share.path)))?;
                    if reading.native.get(dataset).is_some_and(|s| s.smb != "off") {
                        return Err(Refused::Wanted(format!(
                            "OpenZFS already shares {dataset} through sharesmb. Turn that off first: zfs set sharesmb=off {dataset}"
                        )));
                    }
                    let there = effective.iter().find(|section| key(&section.name) == *at);
                    if there.is_some_and(|s| old.as_ref().is_none_or(|old| !s.is_only(old))) {
                        return Err(Refused::Wanted(format!(
                            "Another Samba file already defines the share {}.",
                            share.name
                        )));
                    }
                    after.insert(at.clone(), share.clone());
                }
                None => {
                    after.remove(at);
                }
            }
            for share in old.iter().chain(wanted) {
                if let Some((name, _)) = filesystem(reading, &share.path) {
                    let target = Target {
                        name: name.into(),
                        guid: reading.datasets[name].guid.to_string(),
                    };
                    datasets.insert(share.path.clone(), target);
                }
            }
        }
        let after: Vec<_> = after.into_values().collect();
        if after == before {
            return Err(Refused::Unchanged);
        }
        if !alike(&after) {
            let why = "All shares of Zino need the same options for Mac clients.";
            return Err(Refused::Wanted(why.into()));
        }
        Ok(Self {
            before,
            after,
            datasets,
        })
    }

    fn sides(&self, at: &str) -> (Option<&SmbShare>, Option<&SmbShare>) {
        let find = |shares: &'_ [SmbShare]| shares.iter().position(|s| key(&s.name) == at);
        (
            find(&self.before).map(|i| &self.before[i]),
            find(&self.after).map(|i| &self.after[i]),
        )
    }

    /// What was asked for, to plan it again.
    pub fn changes(&self) -> SmbChanges {
        let names = self.before.iter().chain(&self.after).map(|s| key(&s.name));
        names
            .filter_map(|at| {
                let (old, new) = self.sides(&at);
                (old != new).then(|| (at.clone(), new.cloned()))
            })
            .collect()
    }

    /// The names of changed shares that Samba knows already, whose clients have to leave.
    pub fn closing(&self) -> Vec<&str> {
        let changed = self.changes();
        let known = self.before.iter().map(|share| share.name.as_str());
        known
            .filter(|name| changed.contains_key(&key(name)))
            .collect()
    }

    /// What loads the file, after it was written.
    pub fn commands(&self) -> Vec<String> {
        let close = self.closing().into_iter();
        let close = close.map(|name| format!("{SMBCONTROL} smbd close-share {}", quote(name)));
        let reload = format!("{SMBCONTROL} smbd reload-config");
        std::iter::once(reload).chain(close).collect()
    }

    /// What Samba does not take as planned, by its configuration before and after the change.
    /// A setting that belongs to nobody's plan counts too: lines after the `include` end up in
    /// the last share of the included file.
    pub fn refused(&self, former: &str, now: &str) -> Vec<String> {
        let (former, now) = (sections(former), sections(now));
        let ours = |section: &Section| {
            let (old, new) = self.sides(&key(&section.name));
            old.or(new).is_some()
        };
        let mut wrong = Vec::new();
        for share in &self.after {
            let at = key(&share.name);
            let found = now.iter().find(|section| key(&section.name) == at);
            if !found.is_some_and(|section| section.is_only(share)) {
                wrong.push(share.name.clone());
            }
        }
        for name in self.closing() {
            let gone = self.sides(&key(name)).1.is_none();
            if gone && now.iter().any(|section| key(&section.name) == key(name)) {
                wrong.push(name.into());
            }
        }
        for section in former.iter().filter(|section| !ours(section)) {
            if now.contains(section) {
                continue;
            }
            wrong.push(match key(&section.name).as_str() {
                "global" => {
                    format!("[global], whose lines have to come before `include = {OWN_SHARES}`")
                }
                _ => format!("[{}] of another file", section.name),
            });
        }
        for section in now.iter().filter(|section| !ours(section)) {
            if !former.iter().any(|known| known.name == section.name) {
                wrong.push(format!("[{}] of another file", section.name));
            }
        }
        wrong
    }

    /// Each changed share with its removed (`-`) and added (`+`) lines.
    pub fn difference(&self) -> Vec<String> {
        let mut difference = Vec::new();
        for at in self.changes().keys() {
            let (old, new) = self.sides(at);
            let (old, new) = (
                old.map(SmbShare::text).unwrap_or_default(),
                new.map(SmbShare::text).unwrap_or_default(),
            );
            let missing = |line: &&str, text: &str| !text.lines().any(|known| known == *line);
            let header = old.lines().next().filter(|line| !missing(line, &new));
            difference.extend(header.map(|line| format!("  {line}")));
            let removed = old.lines().filter(|line| missing(line, &new));
            difference.extend(removed.map(|line| format!("- {line}")));
            let added = new.lines().filter(|line| missing(line, &old));
            difference.extend(added.map(|line| format!("+ {line}")));
        }
        difference
    }
}

/// The shares of other files without the options for Mac clients.
pub fn without_mac(samba: &str, own: &[SmbShare]) -> Vec<String> {
    let sections = sections(samba);
    let global = sections.iter().find(|section| section.name == "global");
    let global = global.map_or("", |section| section.text(MODULES));
    let others = sections.iter().filter(|section| {
        let modules = match section.text(MODULES) {
            "" => global,
            modules => modules,
        };
        section.is_storage()
            && !own
                .iter()
                .any(|share| key(&share.name) == key(&section.name))
            && !words(modules).iter().any(|module| module == "fruit")
    });
    others.map(|section| section.name.clone()).collect()
}

/// The modules from `[global]`, which a share with modules of its own does without.
pub fn global_modules(samba: &str) -> Option<String> {
    let global = sections(samba).into_iter().find(|s| s.name == "global")?;
    let modules = global.text(MODULES);
    (!modules.is_empty()).then(|| modules.into())
}

/// Whether Samba lets clients in without an account at all.
pub fn takes_guests(samba: &str) -> bool {
    let global = sections(samba).into_iter().find(|s| s.name == "global");
    let policy = global.map(|section| section.text("map to guest").to_lowercase());
    policy.is_some_and(|policy| matches!(policy.as_str(), "bad user" | "bad password"))
}

/// Whether Samba reads Zino's file.
pub fn includes_own(samba: &str) -> bool {
    let include = |line: &str| line.trim().strip_prefix("include = ") == Some(OWN_SHARES);
    samba.lines().any(include)
}

/// `smb.conf` with another file in place of Zino's, or `None` unless it includes Zino's once.
pub fn with_own(main: &str, other: &str) -> Option<String> {
    let mut found = 0;
    let lines = main.lines().map(|line| match line.split_once('=') {
        // Samba ignores case and spaces in the name of a setting.
        Some((name, value))
            if name
                .replace([' ', '\t'], "")
                .eq_ignore_ascii_case("include")
                && value.trim() == OWN_SHARES =>
        {
            found += 1;
            format!("include = {other}\n")
        }
        _ => format!("{line}\n"),
    });
    let text = lines.collect();
    (found == 1).then_some(text)
}

/// Samba's configuration as `testparm -s` printed it.
pub fn effective(capture: Capture<'_>) -> Result<String, ReadError> {
    match capture {
        Capture::Success { stdout, .. } => std::str::from_utf8(stdout)
            .map(str::to_owned)
            .map_err(|_| ReadError::InvalidOutput),
        Capture::Error(error) => Err(error),
    }
}

/// A client that uses a share now.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub share: String,
    /// Its address or name.
    pub machine: String,
}

/// The output of `smbstatus --json --shares`.
pub fn connections(capture: Capture<'_>) -> Result<BTreeSet<Connection>, ReadError> {
    #[derive(Deserialize)]
    struct Used {
        service: String,
        machine: String,
    }
    #[derive(Deserialize)]
    struct Status {
        tcons: BTreeMap<String, Used>,
    }
    let (text, _) = capture.complete()?;
    let status: Status = serde_json::from_slice(text).map_err(|_| ReadError::InvalidOutput)?;
    let used = status.tcons.into_values().map(|used| Connection {
        share: used.service,
        machine: used.machine,
    });
    Ok(used.collect())
}
