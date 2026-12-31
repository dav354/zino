//! Samba in memory: it prints its configuration as `testparm -s` does.

use std::collections::BTreeMap;

use zino_core::change::Passphrase;
use zino_core::query::Run;
use zino_core::share::OWN_SHARES;

/// `[global]` with the line that reads Zino's file.
pub const INCLUDING: &str =
    "[global]\n\tserver role = standalone server\n\tinclude = /etc/samba/zino.conf\n";

pub struct Samba {
    /// `smb.conf` as `testparm -s` prints it.
    pub main: String,
    pub own: Option<String>,
    /// Text in Zino's file that makes the whole configuration invalid.
    pub rejects: Option<&'static str>,
    /// Whether Zino's file can be written.
    pub writable: bool,
    /// How often it still loads anything.
    pub loads: usize,
    /// The shares whose clients were disconnected.
    pub closed: Vec<String>,
    /// Its own accounts: whether each is enabled, and its password.
    pub accounts: BTreeMap<String, (bool, String)>,
    /// Whether `smbpasswd` works.
    pub passwd: bool,
}

impl Samba {
    pub fn new(main: &str) -> Self {
        Self {
            main: main.into(),
            own: None,
            rejects: None,
            writable: true,
            loads: usize::MAX,
            closed: Vec::new(),
            accounts: BTreeMap::new(),
            passwd: true,
        }
    }

    /// The whole configuration with `own` in place of Zino's file, or `None` if it is invalid.
    pub fn with(&self, own: &str) -> Option<String> {
        if self.rejects.is_some_and(|word| own.contains(word)) {
            return None;
        }
        let include = format!("\tinclude = {OWN_SHARES}\n");
        // Defaults are left out.
        let lines = own
            .lines()
            .filter(|line| !line.starts_with('#') && line.trim() != "read only = yes");
        let own: String = lines.map(|line| format!("{line}\n")).collect();
        // What follows the include belongs to the last share of the file.
        Some(self.main.replace(&include, &format!("{include}{own}")))
    }

    pub fn read(&self) -> Run {
        match self.with(self.own.as_deref().unwrap_or_default()) {
            Some(text) => success(text),
            None => Run::Error(zino_core::zpool::ReadError::CommandFailed),
        }
    }

    pub fn replace(&mut self, own: Option<String>) -> bool {
        if self.writable {
            self.own = own;
        }
        self.writable
    }

    /// `pdbedit -L -v`.
    pub fn listed(&self) -> Run {
        let entry = |(name, (enabled, _)): (&String, &(bool, String))| {
            let flags = if *enabled { "U " } else { "DU" };
            format!(
                "---------------\nUnix username:        {name}\nAccount Flags:        [{flags}         ]\n"
            )
        };
        success(self.accounts.iter().map(entry).collect())
    }

    /// `pdbedit -P "min password length"`, here with more than Samba's usual 5.
    pub fn minimum(&self) -> Run {
        success("account policy \"min password length\" value is: 10\n".into())
    }

    /// `smbpasswd`, which takes any password from root.
    pub fn smbpasswd(&mut self, args: &[String], secret: Option<&Passphrase>) -> bool {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        if !self.passwd {
            return false;
        }
        match (args.as_slice(), secret) {
            (["-s", "-a", name], Some(secret)) => {
                let lines = String::from_utf8(secret.twice().0.clone()).unwrap();
                let (first, second) = lines.split_once('\n').unwrap();
                assert_eq!(first, second);
                self.accounts.insert((*name).into(), (true, first.into()));
                true
            }
            (["-x", name], None) => self.accounts.remove(*name).is_some(),
            ([option @ ("-d" | "-e"), name], None) => {
                let entry = self.accounts.get_mut(*name);
                entry.map(|entry| entry.0 = *option == "-e").is_some()
            }
            other => panic!("smbpasswd does not take {other:?}"),
        }
    }

    pub fn load(&mut self, closing: Vec<String>) -> bool {
        if self.loads == 0 {
            return false;
        }
        self.loads -= 1;
        self.closed.extend(closing);
        true
    }
}

fn success(text: String) -> Run {
    Run::Success {
        stdout: text.into_bytes(),
        stderr: Vec::new(),
    }
}
