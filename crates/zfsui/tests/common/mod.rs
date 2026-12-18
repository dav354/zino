#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Mutex;

use zfsui::host::{Query, Run, Runner};

pub const LIST: &[u8] =
    include_bytes!("../../../../tests/fixtures/debian-13/openzfs-2.3.9/healthy-list.json");
pub const EMPTY: &[u8] =
    include_bytes!("../../../../tests/fixtures/debian-13/openzfs-2.3.9/empty-status.json");

pub fn probes() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../../../tests/fixtures/debian-13/openzfs-2.3.9/probes.json"
    ))
    .unwrap()
}

pub fn ok(stdout: &[u8]) -> Run {
    Run::Success {
        stdout: stdout.to_vec(),
        stderr: Vec::new(),
    }
}

/// Answers from fixtures and records every query.
pub struct Recorder {
    pub replies: HashMap<Query, Run>,
    calls: Mutex<Vec<Query>>,
}

impl Recorder {
    pub fn new(list: Run, status: Run) -> Self {
        Self {
            replies: HashMap::from([(Query::PoolList, list), (Query::PoolStatus, status)]),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn calls(&self) -> Vec<Query> {
        self.calls.lock().unwrap().clone()
    }
}

impl Runner for Recorder {
    async fn run(&self, query: Query) -> Run {
        self.calls.lock().unwrap().push(query);
        self.replies[&query].clone()
    }
}
