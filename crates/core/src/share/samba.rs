//! Changes to Zino's own Samba shares, planned and compared like the exports (ADR 0033).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::plan::{HEADER, Reading, Refused, filesystem, shareable, unmounted};
use super::smb::{Section, key, sections};
use super::{Access, OWN_SHARES};
use crate::change::Target;
use crate::format::quote;
use crate::query::SMBCONTROL;
use crate::zpool::{Capture, ReadError};

/// Names with a meaning of their own in Samba or on Windows.
const RESERVED: [&str; 6] = ["global", "homes", "printers", "print$", "ipc$", "admin$"];

/// One filesystem for one or more accounts and groups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmbShare {
    pub name: String,
    pub path: String,
    /// A group starts with `@`.
    pub accounts: Vec<Access>,
}

impl SmbShare {
    /// Its section in the file.
    pub fn text(&self) -> String {
        let names = |only_writers: bool| {
            let accounts = self.accounts.iter().filter(|a| a.write || !only_writers);
            let names: Vec<_> = accounts.map(|a| a.who.as_str()).collect();
            names.join(" ")
        };
        let writers = match names(true) {
            none if none.is_empty() => none,
            writers => format!("   write list = {writers}\n"),
        };
        // Otherwise a second writer could only read the files that the first one creates.
        format!(
            "[{}]\n   path = {path}\n   read only = yes\n   valid users = {}\n{writers}   \
             inherit permissions = yes\n   root preexec = /usr/bin/mountpoint -q '{path}'\n   root preexec close = yes\n",
            self.name,
            names(false),
            path = self.path,
        )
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
        if self.accounts.is_empty() {
            return Err("Choose at least one account or group.".into());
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
fn check_account(who: &str) -> Result<(), String> {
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
    let shares = sections(text).into_iter().map(|section| SmbShare {
        path: section.text("path").into(),
        accounts: section.access(),
        name: section.name,
    });
    let shares: Vec<_> = shares.collect();
    let sound = shares.iter().all(|share| share.check().is_ok())
        && shares.is_sorted_by(|a, b| key(&a.name) < key(&b.name))
        && write_shares(&shares) == text;
    sound.then_some(shares)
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
                        .ok_or_else(|| Refused::Wanted(unmounted(&share.path)))?;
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
