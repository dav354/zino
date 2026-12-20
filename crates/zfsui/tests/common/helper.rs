//! A fake root for the write helper and scratch directories for its socket.
#![allow(dead_code)]

use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use zfsui::helper::{Listen, Root};
use zfsui::host::Run;

use super::{ok, stage};

/// Answers status from a list of guest stages, one per call, and records every command.
pub struct Fake {
    pub statuses: Mutex<Vec<Run>>,
    pub commands: Mutex<Vec<Vec<String>>>,
    pub command: Run,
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
        }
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
