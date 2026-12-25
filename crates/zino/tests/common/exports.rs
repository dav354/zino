//! An NFS server in memory: it loads the files with exports as `exportfs -ra` does.

use zino_core::query::Run;
use zino_core::share::{
    Configured, EXPORTS, Files, NFS_CONF, NfsServer, NfsSettings, NfsVersion, OWN_EXPORTS,
    OWN_NFS_CONF,
};
use zino_core::zpool::ReadError;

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
    /// How it runs, and who is connected.
    pub server: NfsServer,
    /// Settings that a restart ignores, by their name.
    pub ignores: Vec<&'static str>,
}

/// What it does without any file.
pub fn defaults() -> NfsSettings {
    NfsSettings {
        threads: 16,
        versions: NfsVersion::ALL.into(),
    }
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
                nfs_conf: Ok(vec![(NFS_CONF.into(), "[nfsd]\n# threads=16\n".into())]),
            },
            skips: Vec::new(),
            writable: true,
            loads: usize::MAX,
            returns: true,
            server: NfsServer {
                settings: defaults(),
                clients: Default::default(),
                more: false,
            },
            ignores: Vec::new(),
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
        let configured = Configured::read(self.files.nfs_conf.as_ref().unwrap());
        let former = std::mem::replace(&mut self.server.settings, defaults().with(&configured));
        if self.ignores.contains(&"threads") {
            self.server.settings.threads = former.threads;
        }
        self.load()
    }

    /// Someone writes this file with settings of the server, or removes it.
    pub fn configure(&mut self, file: &str, text: Option<String>) -> bool {
        if !self.writable {
            return false;
        }
        let files = self.files.nfs_conf.as_mut().unwrap();
        files.retain(|(path, _)| path != file);
        files.extend(text.map(|text| (file.to_owned(), text)));
        files.sort();
        true
    }

    pub fn own_conf(&self) -> Option<&str> {
        let files = self.files.nfs_conf.as_ref().unwrap();
        let own = files.iter().find(|(path, _)| path == OWN_NFS_CONF);
        own.map(|(_, text)| text.as_str())
    }

    /// The last line for `key`, as `nfsconf --get` answers.
    pub fn setting(&self, key: &str) -> Run {
        let files = self.files.nfs_conf.as_ref().unwrap();
        let lines = files.iter().flat_map(|(_, text)| text.lines());
        let mut values = lines.filter_map(|line| line.strip_prefix(key)?.strip_prefix('='));
        match values.next_back() {
            Some(value) => Run::Success {
                stdout: format!("{value}\n").into(),
                stderr: Vec::new(),
            },
            None => Run::Error(ReadError::CommandFailed),
        }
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
