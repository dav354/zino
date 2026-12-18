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
    /// Replies swapped in after the recorder is shared, e.g. between two page loads.
    later: Mutex<HashMap<Query, Run>>,
    calls: Mutex<Vec<Query>>,
}

impl Recorder {
    pub fn new(list: Run, status: Run) -> Self {
        Self {
            replies: HashMap::from([(Query::PoolList, list), (Query::PoolStatus, status)]),
            later: Mutex::new(HashMap::new()),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn calls(&self) -> Vec<Query> {
        self.calls.lock().unwrap().clone()
    }

    pub fn replace(&self, query: Query, run: Run) {
        self.later.lock().unwrap().insert(query, run);
    }

    /// Edit the JSON a query will return from now on.
    pub fn edit(&self, query: Query, edit: impl FnOnce(&mut serde_json::Value)) {
        let current = self.later.lock().unwrap().get(&query).cloned();
        let Some(Run::Success { stdout, .. }) =
            current.or_else(|| self.replies.get(&query).cloned())
        else {
            panic!("{query:?} has no successful reply")
        };
        let mut doc = serde_json::from_slice(&stdout).unwrap();
        edit(&mut doc);
        self.replace(query, ok(&serde_json::to_vec(&doc).unwrap()));
    }
}

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/debian-13/openzfs-2.3.9"
);

fn fixture(name: &str) -> Run {
    ok(&std::fs::read(format!("{FIXTURES}/{name}")).unwrap())
}

/// The two-pool Debian guest capture, answering all six queries.
pub fn guest() -> Recorder {
    let mut runner = Recorder::new(
        fixture("inventory-list.json"),
        fixture("inventory-status.json"),
    );
    let version = probes()["baseline"][1]["stdout"]
        .as_str()
        .unwrap()
        .to_owned();
    runner.replies.extend([
        (Query::Version, ok(version.as_bytes())),
        (Query::PoolFeatures, fixture("inventory-features.json")),
        (Query::DatasetList, fixture("inventory-datasets.json")),
        (
            Query::DatasetProperties,
            fixture("inventory-properties.json"),
        ),
    ]);
    runner
}

/// Edit one captured JSON document in memory.
pub fn change(runner: &mut Recorder, query: Query, edit: impl FnOnce(&mut serde_json::Value)) {
    let Run::Success { stdout, .. } = runner.replies.get_mut(&query).unwrap() else {
        panic!("{query:?} has no successful reply")
    };
    let mut doc = serde_json::from_slice(stdout).unwrap();
    edit(&mut doc);
    *stdout = serde_json::to_vec(&doc).unwrap();
}

impl Runner for Recorder {
    async fn run(&self, query: Query) -> Run {
        self.calls.lock().unwrap().push(query);
        // Unscripted queries behave like a host without that tool.
        let missing = Run::Error(zfsui::zpool::ReadError::Unavailable);
        let later = self.later.lock().unwrap().get(&query).cloned();
        later
            .or_else(|| self.replies.get(&query).cloned())
            .unwrap_or(missing)
    }
}
