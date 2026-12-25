//! Shares as `testparm` prints them, and which of them Zino's own file defines.

use std::collections::BTreeMap;

use super::samba::{SmbShare, own_shares};
use super::{Access, OWN_SHARES, Origin, Protocol, Share, State, words};
use crate::dataset::Sharing;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Section {
    pub(super) name: String,
    pub(super) values: BTreeMap<String, String>,
}

pub(super) fn sections(text: &str) -> Vec<Section> {
    let mut found: Vec<Section> = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            found.push(Section {
                name: name.into(),
                values: BTreeMap::new(),
            });
        } else if let (Some(section), Some((key, value))) = (found.last_mut(), line.split_once('='))
            && !line.starts_with(['#', ';'])
        {
            let value = value.trim().to_owned();
            section.values.insert(key.trim().to_lowercase(), value);
        }
    }
    found
}

/// Samba tells no names apart by their case.
pub fn key(name: &str) -> String {
    name.to_lowercase()
}

impl Section {
    pub(super) fn text(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }

    pub(super) fn on(&self, key: &str, default: bool) -> bool {
        match self.text(key).to_lowercase().as_str() {
            "" => default,
            value => matches!(value, "yes" | "true" | "on" | "1"),
        }
    }

    /// The names of a list, which spaces or commas separate.
    pub(super) fn names(&self, key: &str) -> Vec<String> {
        words(&self.text(key).replace(',', " "))
    }

    /// Whether an account of the share may write, by the name in its lists.
    pub(super) fn may_write(&self, who: &String, readers: &[String], writers: &[String]) -> bool {
        writers.contains(who) || !self.on("read only", true) && !readers.contains(who)
    }

    pub(super) fn access(&self) -> Vec<Access> {
        let writable = !self.on("read only", true);
        let (readers, writers) = (self.names("read list"), self.names("write list"));
        let one = |who: String| {
            let write = self.may_write(&who, &readers, &writers);
            Access { who, write }
        };
        let valid = self.names("valid users");
        let mut access = Vec::new();
        if self.on("guest ok", false) {
            access.push(Access {
                who: "guests".into(),
                write: writable,
            });
        }
        if valid.is_empty() {
            access.push(Access {
                who: "all SMB accounts".into(),
                write: writable,
            });
            let named = readers.iter().chain(&writers).cloned().map(one);
            // The others are the same as every account.
            access.extend(named.filter(|a| a.write != writable));
        } else {
            access.extend(valid.into_iter().map(one));
        }
        access
    }

    /// Whether it says exactly what Zino wrote for `share`. Samba leaves out `read only = yes`.
    pub(super) fn is_only(&self, share: &SmbShare) -> bool {
        let meant = |section: &Self| {
            let mut values = section.values.clone();
            if section.on("read only", true) {
                values.remove("read only");
            }
            for value in values.values_mut() {
                for word in ["yes", "no"] {
                    if value.eq_ignore_ascii_case(word) {
                        *value = word.into();
                    }
                }
            }
            values
        };
        let wanted = sections(&share.text());
        self.name == share.name && meant(self) == meant(&wanted[0])
    }

    /// Printers and their drivers are no storage.
    pub(super) fn is_storage(&self) -> bool {
        !matches!(self.name.as_str(), "global" | "printers" | "print$")
            && !self.on("printable", false)
    }

    fn share(&self, origin: Origin, state: State) -> Share {
        Share {
            protocol: Protocol::Smb,
            name: self.name.clone(),
            path: self.text("path").into(),
            access: self.access(),
            origin,
            file: matches!(origin, Origin::Managed | Origin::Edited).then(|| OWN_SHARES.into()),
            state,
            guarded: self.text("root preexec").contains("mountpoint -q")
                && self.on("root preexec close", false),
            dataset: None,
            whole: false,
        }
    }
}

/// The shares of the `effective` configuration, and those of Zino's file `own` that it lacks.
pub(super) fn shares(effective: &str, own: &str, runs: bool) -> Vec<Share> {
    let zino = match own_shares(own) {
        Some(_) => Origin::Managed,
        None => Origin::Edited,
    };
    let own = sections(own);
    let effective = sections(effective);
    let same = |a: &Section, b: &Section| key(&a.name) == key(&b.name);
    let missing = own.iter().filter(|o| !effective.iter().any(|e| same(o, e)));
    let missing = missing.map(|section| section.share(zino, State::Inactive));
    let known = effective.iter().filter(|s| s.is_storage()).map(|section| {
        // Samba merges two sections with one name, so another file shows in the values.
        let origin = match own.iter().find(|o| same(o, section)) {
            None => Origin::External,
            Some(o) if (o.text("path"), o.access()) == (section.text("path"), section.access()) => {
                zino
            }
            Some(_) => Origin::Conflict,
        };
        let state = match runs && section.on("available", true) {
            true => State::Active,
            false => State::Inactive,
        };
        section.share(origin, state)
    });
    known.chain(missing).collect()
}

/// The name under which `sharesmb` shares a dataset.
pub(super) fn native_name(dataset: &str) -> String {
    dataset.replace(['/', ' ', ':'], "_")
}

/// What `sharesmb` asks for. Only root and members of `sambashare` see whether it is in use.
pub(super) fn native(native: &BTreeMap<String, Sharing>) -> Vec<Share> {
    let shared = native
        .iter()
        .filter(|(_, sharing)| sharing.smb != "off" && sharing.mountable);
    let shares = shared.map(|(dataset, _)| Share {
        protocol: Protocol::Smb,
        name: native_name(dataset),
        path: String::new(),
        access: Vec::new(),
        origin: Origin::OpenZfs,
        file: None,
        state: State::Unknown,
        guarded: true,
        dataset: Some((dataset.clone(), false)),
        whole: true,
    });
    shares.collect()
}
