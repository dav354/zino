//! A fake root for the write helper and scratch directories for its socket.
#![allow(dead_code)]

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use zfsui::helper::{Listen, Root};
use zfsui::host::{Query, Run};

use super::{ok, stage};

/// Answers status from a list of guest stages, one per call, and records every command.
pub struct Fake {
    pub statuses: Mutex<Vec<Run>>,
    pub commands: Mutex<Vec<Vec<String>>>,
    pub command: Run,
    /// Root readings other than status; unscripted ones are unavailable.
    pub readings: Mutex<HashMap<Query, Run>>,
    /// Readings that replace the above once a `zfs` command ran.
    pub after_zfs: Mutex<HashMap<Query, Run>>,
}

impl Fake {
    pub fn new(statuses: &[&str]) -> Self {
        Self::with(statuses.iter().map(|s| stage(s)).collect())
    }

    /// Answer status with these readings in turn, then repeat the last.
    pub fn with(statuses: Vec<Run>) -> Self {
        Self {
            statuses: Mutex::new(statuses.into_iter().rev().collect()),
            commands: Mutex::new(Vec::new()),
            command: ok(b""),
            readings: Mutex::new(HashMap::new()),
            after_zfs: Mutex::new(HashMap::new()),
        }
    }

    /// Root sees the two-pool Debian inventory.
    pub fn inventory(statuses: &[&str]) -> Self {
        let fake = Self::new(statuses);
        let guest = super::guest();
        for query in [Query::PoolList, Query::DatasetList] {
            fake.set(query.clone(), guest.replies[&query].clone());
        }
        fake
    }

    pub fn set(&self, query: Query, run: Run) {
        self.readings.lock().unwrap().insert(query, run);
    }

    /// Edit the JSON a root reading returns from now on.
    pub fn edit(&self, query: Query, edit: impl FnOnce(&mut serde_json::Value)) {
        let mut readings = self.readings.lock().unwrap();
        let Some(Run::Success { stdout, .. }) = readings.get_mut(&query) else {
            panic!("{query:?} has no successful reading")
        };
        let mut doc = serde_json::from_slice(stdout).unwrap();
        edit(&mut doc);
        *stdout = serde_json::to_vec(&doc).unwrap();
    }

    pub fn commands(&self) -> Vec<Vec<String>> {
        self.commands.lock().unwrap().clone()
    }
}

impl Root for Fake {
    async fn status(&self) -> Run {
        let mut statuses = self.statuses.lock().unwrap();
        if statuses.len() > 1 {
            statuses.pop().unwrap()
        } else {
            statuses[0].clone()
        }
    }

    async fn zpool(&self, args: Vec<String>) -> Run {
        self.commands.lock().unwrap().push(args);
        self.command.clone()
    }

    async fn zfs(&self, args: Vec<String>) -> Run {
        self.commands.lock().unwrap().push(args);
        let after = std::mem::take(&mut *self.after_zfs.lock().unwrap());
        self.readings.lock().unwrap().extend(after);
        self.command.clone()
    }

    async fn read(&self, query: Query) -> Run {
        let readings = self.readings.lock().unwrap();
        readings
            .get(&query)
            .cloned()
            .unwrap_or(Run::Error(zfsui::zpool::ReadError::Unavailable))
    }
}

/// A fresh directory for one socket test, removed afterwards.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zfsui-helper-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    pub fn listen(&self, operator: u32) -> Listen {
        let owner = std::fs::metadata(&self.0).unwrap().uid();
        Listen {
            socket: self.0.join("run").join(format!("{operator}.sock")),
            operator,
            directory_owner: owner,
            read_only: false,
            datasets: None,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A directory this process creates carries its UID.
pub fn own_uid() -> u32 {
    let scratch = Scratch::new();
    std::fs::metadata(&scratch.0).unwrap().uid()
}
