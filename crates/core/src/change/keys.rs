//! Plans for OpenZFS encryption roots. Key material is not part of a plan.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use super::in_subtree;
use super::mountpoint::of_system;
use crate::dataset::DatasetName;
use crate::format::quote;
use crate::secret::Wiped;

pub const ENCRYPTION_FEATURE: &str = "feature@encryption";
pub(super) const KEY_PROPERTIES: &[&str] = &["keyformat=passphrase", "keylocation=prompt"];

/// The Apply request can carry a passphrase; debug output cannot.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Passphrase(String);

impl fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Passphrase([redacted])")
    }
}

impl From<String> for Passphrase {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl Passphrase {
    pub const MIN_BYTES: usize = 8;
    pub const MAX_BYTES: usize = 512;

    pub fn valid(&self) -> bool {
        (Self::MIN_BYTES..=Self::MAX_BYTES).contains(&self.0.len())
            && !self.0.bytes().any(|b| b.is_ascii_control())
    }

    pub fn bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    /// Two equal lines, for a program that asks for a repetition. The last one has no end.
    pub fn twice(&self) -> Wiped {
        let mut lines = Wiped::with_capacity(2 * self.0.len() + 1);
        lines.0.extend_from_slice(self.bytes());
        lines.0.push(b'\n');
        lines.0.extend_from_slice(self.bytes());
        lines
    }

    pub fn hex(&self) -> Hex<'_> {
        Hex(self.bytes())
    }

    pub fn from_hex(text: &str) -> Option<Self> {
        let digit = |b: u8| char::from(b).to_digit(16);
        let (pairs, rest) = text.as_bytes().as_chunks::<2>();
        let mut bytes = Wiped::with_capacity(pairs.len());
        for &[high, low] in pairs {
            bytes.0.push((digit(high)? << 4 | digit(low)?) as u8);
        }
        std::str::from_utf8(&bytes.0).ok()?;
        let text = String::from_utf8(std::mem::take(&mut bytes.0)).ok()?;
        rest.is_empty().then_some(Self(text))
    }
}

/// Writes each byte directly to the output, so no other buffer holds the passphrase.
pub struct Hex<'a>(&'a [u8]);

impl fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl Drop for Passphrase {
    fn drop(&mut self) {
        // Taking the bytes keeps their allocation, so this wipes the original.
        crate::secret::wipe(&mut std::mem::take(&mut self.0).into_bytes());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyAction {
    Load,
    Unload,
    Change,
}

impl KeyAction {
    pub fn command(self) -> &'static str {
        match self {
            Self::Load => "load-key",
            Self::Unload => "unload-key",
            Self::Change => "change-key",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Load => "load key",
            Self::Unload => "unload key",
            Self::Change => "change key",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyState {
    pub guid: u64,
    pub root: String,
    pub format: String,
    pub location: String,
    pub status: String,
    pub mount: Option<KeyMount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyMount {
    pub mounted: bool,
    pub mountpoint: String,
    pub(crate) canmount: String,
    pub shared: bool,
}

impl KeyMount {
    pub(crate) fn mountable(&self) -> bool {
        self.mountpoint.starts_with('/') && matches!(self.canmount.as_str(), "on" | "noauto")
    }
}

/// Another filesystem or volume that uses the key of the root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyMember {
    pub name: String,
    pub guid: u64,
    pub mount: Option<KeyMount>,
}

/// Why something stays unmounted although its key is loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unmounted<'a> {
    Volume,
    /// Its `canmount`.
    Canmount(&'a str),
    /// Its `mountpoint`, which is no path.
    NoPath(&'a str),
    /// A directory of the system, which it would hide.
    System(&'a str),
    /// This one is mounted at the same path.
    Hidden(&'a str),
}

/// The command for root that unmounts `name`.
fn unmount_command(name: &str, mount: &KeyMount) -> String {
    let command = match mount.mountpoint.starts_with('/') {
        true => "zfs unmount",
        false => "umount",
    };
    format!("`{command} {}`", quote(name))
}

fn key_path(location: &str) -> Option<&str> {
    let path = location.strip_prefix("file://")?;
    let rest = path.strip_prefix('/')?;
    (rest.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && !path.bytes().any(|b| b.is_ascii_control()))
    .then_some(path)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyPlan {
    pub name: String,
    pub action: KeyAction,
    pub before: KeyState,
    pub members: Vec<KeyMember>,
}

impl KeyPlan {
    pub fn inspect(
        state: &BTreeMap<String, KeyState>,
        name: &str,
        action: KeyAction,
        grant: &str,
    ) -> Result<Self, String> {
        let before = state
            .get(name)
            .ok_or("The dataset is not in the key reading.")?;
        let plan = Self {
            name: name.into(),
            action,
            before: before.clone(),
            members: state
                .iter()
                .filter(|(other, key)| *other != name && key.root == name)
                .map(|(name, key)| KeyMember {
                    name: name.clone(),
                    guid: key.guid,
                    mount: key.mount.clone(),
                })
                .collect(),
        };
        if action == KeyAction::Change && plan.file().is_some() {
            return Err(
                "This root loads its key from a file. Change that key outside Zino; a new passphrase here would switch it to a prompt and stop unattended unlocking.".into(),
            );
        }
        if !plan.supported() {
            return Err(
                "This action requires a passphrase encryption root in the appropriate key state."
                    .into(),
            );
        }
        if !plan.in_grant(grant) {
            return Err("The key is shared by a dataset outside the helper's grant.".into());
        }
        if action == KeyAction::Unload {
            // Native unmount can also unmount descendants that inherit the mountpoint.
            let blocks = |(other, key): (&String, &KeyState), mount: &KeyMount| {
                mount.mounted
                    && match other == name {
                        true => !mount.mountable() || mount.shared,
                        false => key.root == name || (plan.unmount() && in_subtree(other, name)),
                    }
            };
            let blocking = state.iter().filter_map(|(other, key)| {
                let mount = key.mount.as_ref()?;
                blocks((other, key), mount).then_some((&mount.mountpoint, other, mount))
            });
            let mut blocking: Vec<_> = blocking.collect();
            // What is mounted inside another one goes first.
            blocking.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
            let commands = blocking
                .iter()
                .map(|(_, other, m)| unmount_command(other, m));
            let commands: Vec<_> = commands.collect();
            if !commands.is_empty() {
                return Err(format!(
                    "Filesystems that are shared, mounted by something else or mounted below this one keep the key in use. Unmount them first as root, in this order: {}.",
                    commands.join(", ")
                ));
            }
        }
        Ok(plan)
    }

    pub fn supported(&self) -> bool {
        DatasetName::parse(&self.name).is_some()
            && self.before.root == self.name
            && self.before.format == "passphrase"
            && (self.before.location == "prompt" || self.file().is_some())
            && match self.action {
                KeyAction::Load => {
                    self.before.status == "unavailable"
                        && !self.before.mount.as_ref().is_some_and(|m| m.mounted)
                }
                KeyAction::Unload => self.before.status == "available",
                // A prompt would replace the configured key file (ADR 0026).
                KeyAction::Change => {
                    self.before.status == "available" && self.before.location == "prompt"
                }
            }
    }

    pub(crate) fn in_grant(&self, grant: &str) -> bool {
        in_subtree(&self.name, grant)
            && self
                .members
                .iter()
                .all(|member| in_subtree(&member.name, grant))
    }

    pub fn file(&self) -> Option<&str> {
        key_path(&self.before.location)
    }

    pub fn needs_passphrase(&self) -> bool {
        self.action == KeyAction::Change
            || (self.action == KeyAction::Load && self.before.location == "prompt")
    }

    /// Everything that a load unlocks, each with how it is mounted or why it is not. Whatever is
    /// mounted inside another one comes after it.
    pub fn unlocked(&self) -> Vec<(&str, Result<&KeyMount, Unmounted<'_>>)> {
        if self.action != KeyAction::Load {
            return Vec::new();
        }
        let root = (self.name.as_str(), self.before.mount.as_ref());
        let members = self.members.iter();
        let members = members.map(|member| (member.name.as_str(), member.mount.as_ref()));
        let mut all: Vec<_> = std::iter::once(root).chain(members).collect();
        let place = |mount: Option<&KeyMount>| mount.map(|mount| mount.mountpoint.clone());
        all.sort_by_key(|(name, mount)| (place(*mount), *name != self.name, *name));
        let mut taken = BTreeMap::new();
        let mut unlocked = Vec::new();
        for (name, mount) in all {
            let result = match mount {
                None => Err(Unmounted::Volume),
                Some(mount) => self.mounts_at(name, mount).and_then(|()| {
                    match taken.insert(mount.mountpoint.as_str(), name) {
                        Some(first) => {
                            taken.insert(mount.mountpoint.as_str(), first);
                            Err(Unmounted::Hidden(first))
                        }
                        None => Ok(mount),
                    }
                }),
            };
            unlocked.push((name, result));
        }
        unlocked
    }

    /// Whether `mount` alone lets `name` be mounted with its root.
    fn mounts_at<'a>(&self, name: &str, mount: &'a KeyMount) -> Result<(), Unmounted<'a>> {
        let (path, canmount) = (mount.mountpoint.as_str(), mount.canmount.as_str());
        // Whoever loads the key of a root wants this one, even if it does not mount on its own.
        let chosen = name == self.name;
        match canmount {
            "on" => {}
            "noauto" if chosen => {}
            other => return Err(Unmounted::Canmount(other)),
        }
        if !path.starts_with('/') {
            Err(Unmounted::NoPath(path))
        } else if !chosen && of_system(path) {
            Err(Unmounted::System(path))
        } else {
            Ok(())
        }
    }

    /// What a load mounts, in order.
    pub fn mounts(&self) -> Vec<(&str, &KeyMount)> {
        let unlocked = self.unlocked().into_iter();
        let mounts = unlocked.filter_map(|(name, mount)| Some((name, mount.ok()?)));
        mounts.collect()
    }

    /// Whether `now` shows `name` as reviewed, apart from the loaded key and its mount.
    pub fn loaded(&self, now: &BTreeMap<String, KeyState>, name: &str, mounted: bool) -> bool {
        let Some(key) = now.get(name) else {
            return false;
        };
        if name == self.name {
            return *key == self.expected(mounted);
        }
        let member = self.members.iter().find(|member| member.name == name);
        member.is_some_and(|member| {
            let mount = member
                .mount
                .clone()
                .map(|mount| KeyMount { mounted, ..mount });
            key.guid == member.guid
                && key.root == self.name
                && key.status == "available"
                && key.mount == mount
        })
    }

    pub fn unmount(&self) -> bool {
        self.action == KeyAction::Unload && self.before.mount.as_ref().is_some_and(|m| m.mounted)
    }

    pub fn args(&self) -> Vec<String> {
        let mut args = vec![self.action.command().into()];
        if self.action == KeyAction::Change {
            args.extend(
                KEY_PROPERTIES
                    .iter()
                    .flat_map(|p| ["-o".into(), (*p).into()]),
            );
        }
        args.extend(["--".into(), self.name.clone()]);
        args
    }

    pub fn expected(&self, mounted: bool) -> KeyState {
        let mut expected = self.before.clone();
        expected.status = if self.action == KeyAction::Unload {
            "unavailable"
        } else {
            "available"
        }
        .into();
        if self.action == KeyAction::Change {
            expected.location = "prompt".into();
        } else if let Some(mount) = &mut expected.mount {
            mount.mounted = mounted;
        }
        expected
    }
}
