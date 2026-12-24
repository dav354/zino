//! Accounts in Samba's own password database, which has nothing to do with Linux passwords.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::smb::sections;
use crate::accounts::Names;
use crate::change::Passphrase;
use crate::format::quote;
use crate::query::SMBPASSWD;
use crate::zpool::{Capture, ReadError};

/// `smbpasswd` refuses anything longer.
const MAX_BYTES: usize = 254;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountAction {
    /// Creates a missing entry and enables a disabled one.
    SetPassword,
    Disable,
    Enable,
    Remove,
}

impl AccountAction {
    /// As in the protocol, for the log.
    pub fn name(self) -> &'static str {
        match self {
            Self::SetPassword => "set_password",
            Self::Disable => "disable",
            Self::Enable => "enable",
            Self::Remove => "remove",
        }
    }
}

/// Why nothing can be planned for an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountRefused {
    /// Root, a part of the system or no account at all.
    NoPerson,
    /// Its entry is like this already, or there is none.
    Unchanged,
}

/// A change to the entry of one Linux account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountPlan {
    pub name: String,
    pub uid: u32,
    pub action: AccountAction,
    /// Whether the entry is enabled, or `None` without one.
    pub before: Option<bool>,
}

impl AccountPlan {
    pub fn inspect(
        users: &Names,
        entries: &BTreeMap<String, bool>,
        name: &str,
        action: AccountAction,
    ) -> Result<Self, AccountRefused> {
        let uid = users.person(name).ok_or(AccountRefused::NoPerson)?;
        let before = entries.get(name).copied();
        let possible = match action {
            AccountAction::SetPassword => true,
            AccountAction::Disable => before == Some(true),
            AccountAction::Enable => before == Some(false),
            AccountAction::Remove => before.is_some(),
        };
        possible
            .then(|| Self {
                name: name.into(),
                uid,
                action,
                before,
            })
            .ok_or(AccountRefused::Unchanged)
    }

    pub fn needs_password(&self) -> bool {
        self.action == AccountAction::SetPassword
    }

    /// The entry afterwards, like `before`.
    pub fn after(&self) -> Option<bool> {
        match self.action {
            AccountAction::SetPassword | AccountAction::Enable => Some(true),
            AccountAction::Disable => Some(false),
            AccountAction::Remove => None,
        }
    }

    fn option(&self) -> &'static str {
        match self.action {
            AccountAction::SetPassword => "-a",
            AccountAction::Disable => "-d",
            AccountAction::Enable => "-e",
            AccountAction::Remove => "-x",
        }
    }

    /// With `-s` it reads the password twice from its standard input.
    pub fn args(&self) -> Vec<String> {
        let silent = self.needs_password().then_some("-s");
        let args = silent.into_iter().chain([self.option(), &self.name]);
        args.map(str::to_owned).collect()
    }

    /// The same for a person, whom it asks for the password.
    pub fn command(&self) -> String {
        format!("{SMBPASSWD} {} {}", self.option(), quote(&self.name))
    }
}

/// The accounts for people that have an entry, and what Samba asks of a password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmbAccounts {
    /// Whether each entry is enabled.
    pub entries: BTreeMap<String, bool>,
    pub minimum: usize,
    /// Whether the helper that answers may change them.
    pub changes: bool,
}

/// The output of `pdbedit -L -v`: every entry and whether it is enabled.
pub fn entries(capture: Capture<'_>) -> Result<BTreeMap<String, bool>, ReadError> {
    let (text, _) = capture.complete()?;
    let text = std::str::from_utf8(text).map_err(|_| ReadError::InvalidOutput)?;
    let mut entries = BTreeMap::new();
    let mut name = None;
    for (key, value) in text.lines().filter_map(|line| line.split_once(':')) {
        match key {
            "Unix username" => name = Some(value.trim().to_owned()),
            "Account Flags" => {
                let name = name.take().ok_or(ReadError::InvalidOutput)?;
                entries.insert(name, !value.contains('D'));
            }
            _ => {}
        }
    }
    match name {
        None => Ok(entries),
        Some(_) => Err(ReadError::InvalidOutput),
    }
}

/// The output of `pdbedit -P "min password length"`.
pub fn minimum(capture: Capture<'_>) -> Result<usize, ReadError> {
    let (text, _) = capture.complete()?;
    let value = std::str::from_utf8(text)
        .ok()
        .and_then(|text| text.lines().find_map(|line| line.split_once(" value is: ")));
    let value = value.and_then(|(_, value)| value.trim().parse().ok());
    value.ok_or(ReadError::InvalidOutput)
}

/// Samba itself accepts any password from root.
pub fn password_fits(password: &Passphrase, minimum: usize) -> bool {
    let bytes = password.bytes();
    // Every byte that continues a character looks like this.
    let characters = bytes.iter().filter(|byte| *byte & 0xc0 != 0x80).count();
    bytes.len() <= MAX_BYTES && characters >= minimum
}

/// Whether this host checks the passwords itself, not a domain or a directory service.
pub fn own_database(effective: &str) -> bool {
    let sections = sections(effective);
    let Some(global) = sections.iter().find(|section| section.name == "global") else {
        return false;
    };
    let value = |key| global.text(key).to_lowercase();
    let alone = matches!(
        value("server role").as_str(),
        "" | "auto" | "standalone" | "standalone server"
    );
    let backend = value("passdb backend");
    let here = ["tdbsam", "smbpasswd"];
    alone
        && matches!(value("security").as_str(), "" | "auto" | "user")
        && (backend.is_empty() || here.iter().any(|name| backend.starts_with(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_names_an_action_like_the_protocol() {
        use AccountAction::*;
        for action in [SetPassword, Disable, Enable, Remove] {
            assert_eq!(serde_json::to_value(action).unwrap(), action.name());
        }
    }

    fn captured(text: &str) -> Capture<'_> {
        Capture::Success {
            stdout: text.as_bytes(),
            stderr: b"",
        }
    }

    /// As Samba 4.22 prints two entries.
    const LISTED: &str = "\
---------------
Unix username:        anna
NT username:
Account Flags:        [U          ]
User SID:             S-1-5-21-3392927761-2800019443-3954883994-1000
Home Directory:       \\\\ZINO\\anna
---------------
Unix username:        ben D
Account Flags:        [DU         ]
";

    #[test]
    fn entries_are_enabled_or_not() {
        let found = entries(captured(LISTED)).unwrap();
        let wanted = [("anna", true), ("ben D", false)];
        assert_eq!(found, wanted.map(|(name, on)| (name.into(), on)).into());
        assert_eq!(entries(captured("")), Ok(BTreeMap::new()));
        for broken in ["Unix username: anna\n", "Account Flags: [U ]\n"] {
            assert_eq!(entries(captured(broken)), Err(ReadError::InvalidOutput));
        }
    }

    #[test]
    fn a_password_follows_sambas_policy() {
        let text = "account policy \"min password length\" description: Minimal password length (default: 5)\naccount policy \"min password length\" value is: 9\n";
        assert_eq!(minimum(captured(text)), Ok(9));
        assert_eq!(minimum(captured("")), Err(ReadError::InvalidOutput));
        let fits = |text: &str| {
            let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
            password_fits(&Passphrase::from_hex(&hex).unwrap(), 9)
        };
        assert!(fits("ninechars") && !fits("ninechar"));
        // Characters count, not their bytes.
        assert!(!fits("pässwörd") && fits("pässwörd1"));
        assert!(fits(&"a".repeat(254)) && !fits(&"a".repeat(255)));
    }

    #[test]
    fn only_people_get_an_entry_and_only_a_change_is_planned() {
        let users = Names::parse(captured(
            "root:x:0:0::/:/bin/sh\nmail:x:8:8::/:/bin/sh\nanna:x:1000:1000::/:/bin/sh\n\
             ben:x:1001:1001::/:/bin/sh\nkim:x:1002:1002::/:/bin/sh\n-a:x:1003:1003::/:/bin/sh\n\
             nobody:x:65534:65534::/:/bin/sh\n",
        ))
        .unwrap();
        let entries = BTreeMap::from([("anna".into(), true), ("ben".into(), false)]);
        let plan = |name, action| AccountPlan::inspect(&users, &entries, name, action);
        use AccountAction::*;
        for name in ["root", "mail", "nobody", "eve", "", "-a"] {
            let refused = plan(name, SetPassword);
            assert_eq!(refused, Err(AccountRefused::NoPerson), "{name}");
        }
        for (name, possible) in [
            ("anna", [Disable, Remove].as_slice()),
            ("ben", &[Enable, Remove]),
            ("kim", &[]),
        ] {
            for action in [Disable, Enable, Remove] {
                let planned = plan(name, action);
                assert_eq!(planned.is_ok(), possible.contains(&action), "{name}");
            }
            let set = plan(name, SetPassword).unwrap();
            assert_eq!((set.after(), set.args().len()), (Some(true), 3));
        }
        let args = |name, action| plan(name, action).unwrap().args();
        assert_eq!(args("kim", SetPassword), ["-s", "-a", "kim"]);
        assert_eq!(args("anna", Disable), ["-d", "anna"]);
        assert_eq!(args("ben", Enable), ["-e", "ben"]);
        assert_eq!(args("ben", Remove), ["-x", "ben"]);
        assert_eq!(plan("ben", Remove).unwrap().after(), None);
        assert_eq!(plan("anna", Disable).unwrap().after(), Some(false));
        let command = plan("anna", SetPassword).unwrap().command();
        assert_eq!(command, "/usr/bin/smbpasswd -a anna");
    }

    #[test]
    fn passwords_of_a_domain_are_not_ours() {
        let global = |lines: &str| own_database(&format!("[global]\n{lines}[x]\n\tpath = /x\n"));
        for ours in [
            "",
            "\tserver role = standalone server\n",
            "\tpassdb backend = tdbsam:/var/lib/samba/private/passdb.tdb\n",
            "\tsecurity = USER\n",
        ] {
            assert!(global(ours), "{ours}");
        }
        for other in [
            "\tserver role = member server\n",
            "\tserver role = active directory domain controller\n",
            "\tsecurity = ADS\n",
            "\tpassdb backend = ldapsam:ldap://localhost\n",
        ] {
            assert!(!global(other), "{other}");
        }
        assert!(!own_database(""));
    }
}
