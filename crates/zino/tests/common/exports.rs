//! An NFS server in memory: it loads the files with exports as `exportfs -ra` does.

use zino_core::share::{EXPORTS, Files, OWN_EXPORTS};

pub struct Exports {
    pub files: Files,
    /// Clients it skips, like names it cannot resolve.
    pub skips: Vec<String>,
    /// Whether Zino's file can be written.
    pub writable: bool,
    /// How often it still loads anything.
    pub loads: usize,
    /// Whether it runs again after a restart.
    pub returns: bool,
}

impl Exports {
    pub fn new(files: &[(&str, &str)]) -> Self {
        let files = files
            .iter()
            .map(|(path, text)| (path.to_string(), text.to_string()));
        let mut server = Self {
            files: Files {
                exports: Ok(files.collect()),
                active: Ok(String::new()),
                own_shares: Ok(String::new()),
                smbd_runs: false,
                avahi_runs: false,
                nfsd_runs: true,
            },
            skips: Vec::new(),
            writable: true,
            loads: usize::MAX,
            returns: true,
        };
        server.load();
        server
    }

    pub fn own(&self) -> Option<&str> {
        let files = self.files.exports.as_ref().unwrap();
        let own = files.iter().find(|(path, _)| path == OWN_EXPORTS);
        own.map(|(_, text)| text.as_str())
    }

    pub fn active(&self) -> &str {
        self.files.active.as_ref().unwrap()
    }

    pub fn replace(&mut self, text: Option<String>) -> bool {
        if !self.writable {
            return false;
        }
        let files = self.files.exports.as_mut().unwrap();
        files.retain(|(path, _)| path != OWN_EXPORTS);
        files.extend(text.map(|text| (OWN_EXPORTS.to_owned(), text)));
        files.sort_by_key(|(path, _)| (path != EXPORTS, path.clone()));
        true
    }

    pub fn restart(&mut self) -> bool {
        self.files.nfsd_runs = self.returns;
        self.load()
    }

    /// One line per client, as the server's own table has them.
    pub fn load(&mut self) -> bool {
        if self.loads == 0 {
            return false;
        }
        self.loads -= 1;
        let mut active = String::new();
        for (_, text) in self.files.exports.as_ref().unwrap() {
            for line in text.lines().filter(|line| line.starts_with('/')) {
                let mut words = line.split(' ');
                let path = words.next().unwrap();
                for client in words {
                    let host = client.split('(').next().unwrap();
                    if !self.skips.iter().any(|skipped| skipped == host) {
                        active += &format!("{path}\t{client}\n");
                    }
                }
            }
        }
        self.files.active = Ok(active);
        true
    }
}
