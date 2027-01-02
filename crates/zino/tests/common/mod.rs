//! Fixtures and fakes for every test binary.

pub mod exports;
pub mod helper;
pub mod lab;
pub mod module;
pub mod nas;
pub mod people;
pub mod provider;
pub mod router;
pub mod samba;
pub mod selftests;
pub mod snapshots;
pub mod timers;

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

/// A recorded file below `tests/fixtures`.
pub fn fixture(path: &str) -> Vec<u8> {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures");
    std::fs::read(format!("{fixtures}/{path}")).unwrap()
}

/// A recording of the Debian guest.
fn debian(name: &str) -> Vec<u8> {
    fixture(&format!("debian-13/openzfs-2.3.9/{name}"))
}

fn debian_json(name: &str) -> serde_json::Value {
    serde_json::from_slice(&debian(name)).unwrap()
}

/// The entry of a recorded list whose `key` is `name`.
fn named(list: &serde_json::Value, key: &str, name: &str) -> serde_json::Value {
    let mut entries = list.as_array().unwrap().iter();
    entries.find(|e| e[key] == name).unwrap().clone()
}

pub fn probes() -> serde_json::Value {
    debian_json("probes.json")
}

pub fn ok(stdout: &[u8]) -> Run {
    Run::Success {
        stdout: stdout.to_vec(),
        stderr: Vec::new(),
    }
}

pub fn lifecycle_probe(name: &str) -> serde_json::Value {
    named(&debian_json("lifecycle.json")["probes"], "name", name)
}

pub fn dataset_probe(name: &str) -> serde_json::Value {
    named(&debian_json("datasets.json")["probes"], "name", name)
}

pub fn share_probe(name: &str) -> serde_json::Value {
    named(&debian_json("shares.json")["probes"], "name", name)
}

/// Answers from fixtures and records every query.
pub struct Recorder {
    pub replies: HashMap<Query, Run>,
    /// Replies swapped in after the recorder is shared, e.g. between two page loads.
    later: Mutex<HashMap<Query, Run>>,
    /// Queries that end only with their time limit, as with a disk that does not answer.
    pub hanging: Mutex<Vec<Query>>,
    calls: Mutex<Vec<Query>>,
    /// The dataset that this host runs from.
    pub root: Option<String>,
}

impl Recorder {
    pub fn new(list: Run, status: Run) -> Self {
        Self {
            replies: HashMap::from([(Query::PoolList, list), (Query::PoolStatus, status)]),
            later: Mutex::new(HashMap::new()),
            hanging: Mutex::new(Vec::new()),
            calls: Mutex::new(Vec::new()),
            root: None,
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

/// The two-pool Debian guest capture, answering all six queries.
pub fn guest() -> Recorder {
    let fixture = |name| ok(&debian(name));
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
        if self.hanging.lock().unwrap().contains(&query) {
            tokio::time::sleep(zino_system::host::TIMEOUT).await;
            return Run::Error(zino_core::zpool::ReadError::TimedOut);
        }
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
            Query::SettableOf(name) | Query::AllProperties(name) => {
                Some(only(scripted(&Query::Settable)?, name))
            }
            _ => None,
        });
        found.unwrap_or(missing)
    }

    fn root_dataset(&self) -> Option<String> {
        self.root.clone()
    }

    /// No NFS server, so nothing in its files.
    async fn share_files(&self) -> zino_core::share::Files {
        exports::Exports::new(&[]).files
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
    let reading = named(&debian_json("metrics.json")["phases"], "name", phase)[when].clone();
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
    let phase = named(&debian_json("metrics.json")["phases"], "name", phase);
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

/// The task observation capture from the Debian guest.
pub fn report() -> serde_json::Value {
    debian_json("tasks.json")
}

/// `zpool status -jpt` from one stage of the guest capture.
pub fn stage(name: &str) -> Run {
    let stage = named(&report()["stages"], "stage", name);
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
    let list = debian_json("inventory-list.json");
    let guid = list["pools"]["tank"]["pool_guid"].clone();
    let mut doc: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    doc["pools"]["tank"]["pool_guid"] = guid.clone();
    doc["pools"]["tank"]["vdevs"]["tank"]["guid"] = guid;
    ok(&serde_json::to_vec(&doc).unwrap())
}
