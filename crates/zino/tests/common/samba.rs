//! Samba in memory: it prints its configuration as `testparm -s` does.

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
            Some(text) => Run::Success {
                stdout: text.into_bytes(),
                stderr: Vec::new(),
            },
            None => Run::Error(zino_core::zpool::ReadError::CommandFailed),
        }
    }

    pub fn replace(&mut self, own: Option<String>) -> bool {
        if self.writable {
            self.own = own;
        }
        self.writable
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
