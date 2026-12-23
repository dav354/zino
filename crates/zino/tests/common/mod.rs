//! Fixtures and fakes for every test binary.

pub mod helper;
pub mod lab;
pub mod nas;
pub mod router;

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use futures_util::future::BoxFuture;
use nas::documents::only;
use zino_core::query::{Query, Run, Runner};
use zino_core::zpool::ReadError;
use zino_system::metrics::{Device, Reader, Source};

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

pub fn lifecycle_probe(name: &str) -> serde_json::Value {
    let report: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/debian-13/openzfs-2.3.9/lifecycle.json"
    ))
    .unwrap();
    report["probes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap()
        .clone()
}

pub fn dataset_probe(name: &str) -> serde_json::Value {
    let report: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/debian-13/openzfs-2.3.9/datasets.json"
    ))
    .unwrap();
    report["probes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap()
        .clone()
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
        self.calls.lock().unwrap().push(query.clone());
        // Unscripted queries behave like a host without that tool.
        let missing = Run::Error(match query {
            // The captures come from OpenZFS 2.3.9, which has none.
            Query::DefaultQuotas(_) => zino_core::zpool::ReadError::UnsupportedOption,
            _ => zino_core::zpool::ReadError::Unavailable,
        });
        let scripted = |query: &Query| {
            let later = self.later.lock().unwrap().get(query).cloned();
            later.or_else(|| self.replies.get(query).cloned())
        };
        let found = scripted(&query).or_else(|| match &query {
            Query::Dataset(name) => Some(only(scripted(&Query::DatasetList)?, name)),
            Query::SettableOf(name) => Some(only(scripted(&Query::Settable)?, name)),
            _ => None,
        });
        found.unwrap_or(missing)
    }
}

/// Metric files from memory, counting every read.
pub struct Files {
    files: Mutex<HashMap<Source, Result<String, ReadError>>>,
    reads: Mutex<Vec<Source>>,
}

impl Files {
    pub fn new(files: HashMap<Source, Result<String, ReadError>>) -> Self {
        Self {
            files: Mutex::new(files),
            reads: Mutex::new(Vec::new()),
        }
    }

    /// Readings of one phase of the Debian guest capture, `before` or `after`.
    pub fn guest(phase: &str, when: &str) -> Self {
        Self::new(guest_metrics(phase, when))
    }

    pub fn set(&self, files: HashMap<Source, Result<String, ReadError>>) {
        *self.files.lock().unwrap() = files;
    }

    pub fn reads(&self, source: Source) -> usize {
        self.reads
            .lock()
            .unwrap()
            .iter()
            .filter(|s| **s == source)
            .count()
    }
}

impl Reader for Files {
    fn read(&self, source: Source) -> BoxFuture<'_, Result<String, ReadError>> {
        self.reads.lock().unwrap().push(source);
        let reply = self
            .files
            .lock()
            .unwrap()
            .get(&source)
            .cloned()
            .unwrap_or(Err(ReadError::Unavailable));
        Box::pin(async move { reply })
    }

    fn devices(&self, _: Vec<String>) -> BoxFuture<'_, BTreeMap<String, Device>> {
        Box::pin(std::future::ready(BTreeMap::new()))
    }
}

pub const SOURCES: [Source; 10] = [
    Source::Arc,
    Source::Stat,
    Source::PressureCpu,
    Source::PressureMemory,
    Source::PressureIo,
    Source::NetDev,
    Source::DiskStats,
    Source::Memory,
    Source::Block,
    Source::Interfaces,
];

pub fn guest_metrics(phase: &str, when: &str) -> HashMap<Source, Result<String, ReadError>> {
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(format!("{FIXTURES}/metrics.json")).unwrap())
            .unwrap();
    let reading = report["phases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == phase)
        .unwrap()[when]
        .clone();
    SOURCES
        .iter()
        .map(|s| {
            let text = reading[s.path()]["stdout"].as_str().unwrap();
            // `ls -1` ends with a newline; the live reader joins names without one.
            (*s, Ok(text.trim_end().to_owned()))
        })
        .collect()
}

/// The `/proc/uptime` difference between two guest readings, in seconds.
pub fn guest_elapsed(phase: &str) -> f64 {
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(format!("{FIXTURES}/metrics.json")).unwrap())
            .unwrap();
    let phase = report["phases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == phase)
        .unwrap()
        .clone();
    let up = |when: &str| -> f64 {
        phase[when]["/proc/uptime"]["stdout"]
            .as_str()
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    up("after") - up("before")
}

fn tasks_report() -> &'static str {
    include_str!("../../../../tests/fixtures/debian-13/openzfs-2.3.9/tasks.json")
}

/// The task observation capture from the Debian guest.
pub fn report() -> serde_json::Value {
    serde_json::from_str(tasks_report()).unwrap()
}

/// `zpool status -jpt` from one stage of the guest capture.
pub fn stage(name: &str) -> Run {
    let report = report();
    let stage = report["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["stage"] == name)
        .unwrap()
        .clone();
    ok(stage["probes"][0]["stdout"].as_str().unwrap().as_bytes())
}

/// One recorded `journalctl` reading.
pub fn journal(index: usize) -> Run {
    ok(report()["journal"][index]["stdout"]
        .as_str()
        .unwrap()
        .as_bytes())
}

/// A task stage with `tank` renamed to the GUID of the inventory capture, so
/// both readings describe one pool, as they would on a real host.
pub fn tank_stage(name: &str) -> Run {
    let Run::Success { stdout, .. } = stage(name) else {
        unreachable!()
    };
    let list: serde_json::Value =
        serde_json::from_slice(&std::fs::read(format!("{FIXTURES}/inventory-list.json")).unwrap())
            .unwrap();
    let guid = list["pools"]["tank"]["pool_guid"].clone();
    let mut doc: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    doc["pools"]["tank"]["pool_guid"] = guid.clone();
    doc["pools"]["tank"]["vdevs"]["tank"]["guid"] = guid;
    ok(&serde_json::to_vec(&doc).unwrap())
}
