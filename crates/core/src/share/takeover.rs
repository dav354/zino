//! What Zino would write in place of a share that something else defines. It never changes that
//! definition itself, so this names what has to go first and what gets lost.

use std::collections::BTreeSet;

use super::nfs::{self, Options};
use super::plan::{Export, Reading, filesystem};
use super::samba::{SmbShare, check_account, own_shares};
use super::smb::{key, native_name, sections};
use super::{Access, OWN_EXPORTS, ZFS_EXPORTS};
use crate::change::in_subtree;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Takeover<T> {
    pub share: T,
    pub lost: Vec<Lost>,
    pub remove: Vec<Removal>,
}

/// A setting that Zino does not write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lost {
    /// With its value, unless that could hold a secret.
    pub setting: String,
    pub effect: String,
    /// Whether it may keep someone out now.
    pub protects: bool,
}

/// What the administrator removes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Removal {
    Lines {
        file: String,
        lines: Vec<String>,
    },
    /// A section of the Samba configuration, whose file `testparm` does not tell.
    Section(String),
    /// Runs a command. These filesystems below have the same value and may inherit it.
    Property {
        command: String,
        below: Vec<String>,
    },
}

type Effect = Option<(bool, &'static str)>;

const COMMAND: &str = "Samba no longer runs this command.";
const MODES: &str = "New files take the permissions of their directory instead.";
const UNKNOWN: Effect = Some((
    true,
    "Zino does not know this setting and what it protects.",
));

fn lost(setting: String, (protects, effect): (bool, &str)) -> Lost {
    Lost {
        setting,
        effect: effect.into(),
        protects,
    }
}

/// The other definitions of an export of the filesystem that is mounted at `path`.
pub fn foreign_export(reading: &Reading<'_>, path: &str) -> Option<Takeover<Export>> {
    let (dataset, _) = filesystem(reading, path).filter(|(_, mounted)| *mounted)?;
    let (mut clients, mut remove) = (Vec::new(), Vec::new());
    let mut seen = BTreeSet::new();
    let files = reading.files.exports.as_ref().ok()?.iter();
    for (file, text) in files.filter(|(file, _)| file != OWN_EXPORTS) {
        let entries = nfs::entries(text).into_iter();
        let here: Vec<_> = entries.filter(|(at, _)| at == path).collect();
        if !here.is_empty() && file != ZFS_EXPORTS {
            remove.push(Removal::Lines {
                file: file.clone(),
                lines: nfs::lines(text, path),
            });
        }
        // Of two entries for one client the server uses only one.
        let new = here.into_iter().flat_map(|(_, clients)| clients);
        clients.extend(new.filter(|(host, _)| seen.insert(host.clone())));
    }
    let shared = |name: &str| reading.native.get(name).map(|sharing| &sharing.nfs);
    remove.extend(property(reading, dataset, "sharenfs", shared));
    if remove.is_empty() {
        return None;
    }
    let options: Vec<_> = clients.iter().map(|(_, o)| Options::parse(o)).collect();
    let all = |wanted: fn(&Options) -> bool| !options.is_empty() && options.iter().all(wanted);
    let export = Export {
        path: path.into(),
        asynchronous: all(|o| !o.sync),
        trust_root: all(|o| !o.root_squash),
        descendants: all(|o| o.descendants),
        clients: clients
            .iter()
            .zip(&options)
            .map(|((who, _), options)| Access {
                who: who.clone(),
                write: options.write,
            })
            .collect(),
    };
    let mut gone = Vec::new();
    for ((host, text), options) in clients.iter().zip(&options) {
        let name = |option: &str| match clients.len() {
            1 => option.to_owned(),
            _ => format!("{option} for {host}"),
        };
        // One export has one answer to these for every client.
        for (differs, option, effect) in [
            (
                !options.sync && !export.asynchronous,
                "async",
                "The server confirms writes only once they are on disk.",
            ),
            (
                !options.root_squash && !export.trust_root,
                "no_root_squash",
                "Root on this client becomes nobody.",
            ),
            (
                options.descendants && !export.descendants,
                "crossmnt",
                "This client sees the filesystems below as empty directories.",
            ),
        ] {
            if differs {
                gone.push(lost(name(option), (false, effect)));
            }
        }
        let known = text.split(',').collect::<BTreeSet<_>>().into_iter();
        gone.extend(known.filter_map(|o| Some(lost(name(o), export_effect(o)?))));
    }
    if clients.is_empty() {
        gone.push(lost(
            "sharenfs".into(),
            (
                false,
                "OpenZFS does not share it now, so its clients are unknown.",
            ),
        ));
    }
    Some(Takeover {
        share: export,
        lost: gone,
        remove,
    })
}

/// What ends with an option of an export, or `None` if nothing does.
fn export_effect(option: &str) -> Effect {
    let (name, value) = option.split_once('=').unwrap_or((option, ""));
    match (name, value) {
        // Written, compared for all clients together, or what the server does anyway.
        (
            "" | "rw" | "ro" | "sync" | "async" | "root_squash" | "no_root_squash" | "crossmnt"
            | "nocrossmnt" | "mountpoint" | "mp" | "subtree_check" | "no_subtree_check" | "hide"
            | "secure" | "wdelay" | "no_all_squash" | "acl" | "auth_nlm" | "secure_locks"
            | "no_pnfs",
            _,
        )
        | ("sec", "sys")
        | ("xprtsec", "none")
        | ("anonuid" | "anongid", "65534") => None,
        ("sec", flavours) if flavours.split(':').any(|flavour| flavour == "sys") => {
            Some((false, "Clients can no longer use Kerberos."))
        }
        ("sec", _) => Some((
            true,
            "Without Kerberos the server trusts each client to say who its users are.",
        )),
        ("xprtsec", _) => Some((true, "Connections without encryption are accepted.")),
        ("all_squash", _) => Some((
            true,
            "Accounts on the clients act under their own numbers instead of one for all.",
        )),
        ("anonuid" | "anongid", _) => Some((false, "Root on a client becomes nobody instead.")),
        ("insecure", _) => Some((
            false,
            "Clients that use a port above 1023 are refused, as macOS does by default.",
        )),
        ("no_wdelay", _) => Some((false, "Small writes can take a little longer.")),
        ("nohide", _) => Some((false, "Clients have to mount it on its own.")),
        ("fsid", "0" | "root") => Some((false, "Clients with NFS 4 have to use the full path.")),
        ("fsid", _) => Some((false, "Connected clients may have to mount it again.")),
        _ => UNKNOWN,
    }
}

/// The Samba share `name` of the filesystem at `path`, if Zino does not define it. `samba` is
/// what `testparm -s` prints.
pub fn foreign_smb(
    reading: &Reading<'_>,
    samba: &str,
    name: &str,
    path: &str,
) -> Option<Takeover<SmbShare>> {
    let (dataset, _) = filesystem(reading, path).filter(|(_, mounted)| *mounted)?;
    let share = |name: &str, accounts| SmbShare {
        name: name.into(),
        path: path.into(),
        accounts,
        ..SmbShare::default()
    };
    let shared = |name: &str| reading.native.get(name).map(|sharing| &sharing.smb);
    if let Some(command) = property(reading, dataset, "sharesmb", shared)
        && key(&native_name(dataset)) == key(name)
    {
        let everyone = "Every SMB account may read and write now. Choose who may.";
        return Some(Takeover {
            share: share(name, Vec::new()),
            lost: vec![lost("sharesmb".into(), (false, everyone))],
            remove: vec![command],
        });
    }
    let own = own_shares(reading.files.own_shares.as_deref().ok()?)?;
    if own.iter().any(|share| key(&share.name) == key(name)) {
        return None;
    }
    let section = sections(samba).into_iter().find(|section| {
        key(&section.name) == key(name) && section.is_storage() && section.text("path") == path
    })?;
    let mut gone = Vec::new();
    let mut accounts: Vec<Access> = Vec::new();
    let valid = section.names("valid users");
    if valid.is_empty() {
        gone.push(lost(
            "valid users".into(),
            (
                false,
                "Every SMB account gets in now. Zino lets in only whom you choose.",
            ),
        ));
    }
    let (readers, writers) = (section.names("read list"), section.names("write list"));
    let named = match valid.is_empty() {
        true => readers.iter().chain(&writers).collect(),
        false => {
            let others = readers.iter().chain(&writers);
            let others = others.filter(|who| !valid.contains(who));
            gone.extend(others.map(|who| {
                let effect = "Its members get what their own entry says.";
                lost(format!("read or write list with {who}"), (false, effect))
            }));
            valid.iter().collect::<Vec<_>>()
        }
    };
    for name in named {
        // Zino has one spelling for a group, whichever source Samba asks first.
        let who = match name.trim_start_matches(['@', '+', '&']) {
            plain if plain.len() < name.len() => format!("@{plain}"),
            plain => plain.to_owned(),
        };
        if check_account(&who).is_err() {
            let effect = "Zino cannot write this name. Choose whom it stands for.";
            gone.push(lost(format!("access of {name}"), (false, effect)));
        } else if accounts.iter().all(|access| access.who != who) {
            let write = section.may_write(name, &readers, &writers);
            accounts.push(Access { who, write });
        }
    }
    for (setting, value) in &section.values {
        if let Some(effect) = share_effect(setting, value) {
            // A command or an unknown setting can hold a password.
            let secret = effect.1 == COMMAND || Some(effect) == UNKNOWN;
            let shown = match secret {
                true => setting.clone(),
                false => format!("{setting} = {value}"),
            };
            gone.push(lost(shown, effect));
        }
    }
    Some(Takeover {
        share: share(&section.name, accounts),
        lost: gone,
        remove: vec![Removal::Section(section.name)],
    })
}

/// Whether a command does only what Zino's own does.
fn guards(command: &str) -> bool {
    let words: Vec<_> = command.split(' ').collect();
    matches!(words[..], [program, "-q", _] if program.ends_with("mountpoint"))
        && !command.contains([';', '&', '|', '$', '`'])
}

/// What ends with a setting of a share, or `None` if nothing does.
fn share_effect(setting: &str, value: &str) -> Effect {
    let on = |value: &str| matches!(value.to_lowercase().as_str(), "yes" | "true" | "1");
    match setting {
        "path" | "read only" | "valid users" | "read list" | "write list" => None,
        "inherit permissions" | "available" if on(value) => None,
        "root preexec close" => None,
        "root preexec" if guards(value) => None,
        "guest ok" | "guest only" if on(value) => {
            Some((false, "Guests get in only if you choose so."))
        }
        "guest ok" | "guest only" => None,
        "comment" => Some((false, "Zino writes no description.")),
        "browseable" | "browsable" if !on(value) => Some((false, "Clients list the share.")),
        "browseable" | "browsable" => None,
        "inherit permissions" | "create mask" | "directory mask" => Some((true, MODES)),
        "force create mode" | "force directory mode" => Some((false, MODES)),
        "force user" | "force group" => {
            Some((false, "Accounts act under their own name in the share."))
        }
        "admin users" => Some((false, "These accounts no longer act as root in the share.")),
        "vfs objects" => Some((
            true,
            "These modules no longer run, such as a recycle bin or a log of accesses.",
        )),
        "hosts allow" | "hosts deny" => Some((true, "Every client address may connect.")),
        "invalid users" => Some((
            true,
            "These accounts get in if you choose them or a group of theirs.",
        )),
        "max connections" => Some((true, "Any number of clients may connect.")),
        "server smb encrypt" | "smb encrypt" => {
            Some((true, "Samba's global setting for encryption counts."))
        }
        "veto files" | "hide files" | "hide unreadable" | "hide dot files" => {
            Some((true, "Clients see these files."))
        }
        "preexec" | "postexec" | "root preexec" | "root postexec" => Some((false, COMMAND)),
        _ => UNKNOWN,
    }
}

/// Turns off how OpenZFS shares `dataset`, if it does.
fn property<'a>(
    reading: &Reading<'_>,
    dataset: &str,
    property: &str,
    value: impl Fn(&str) -> Option<&'a String>,
) -> Option<Removal> {
    let now = value(dataset).filter(|value| *value != "off")?;
    let below = reading.native.keys();
    let below = below.filter(|name| *name != dataset && in_subtree(name, dataset));
    Some(Removal::Property {
        command: format!("zfs set {property}=off {}", crate::format::quote(dataset)),
        below: below
            .filter(|name| value(name) == Some(now))
            .cloned()
            .collect(),
    })
}
