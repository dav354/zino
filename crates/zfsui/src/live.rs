//! One sampler per `serve` process and the events it sends to subscribers.
//!
//! Nothing is stored durably. After a gap or a restart a client gets a
//! snapshot built from a fresh reading (ADR 0016).

use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::format::rfc3339;
use crate::host::{Query, Runner};
use crate::task::{self, State, Task};
use crate::zpool::ReadError;

/// Sampling interval while work is running or paused, and otherwise.
pub const BUSY: Duration = Duration::from_secs(2);
pub const IDLE: Duration = Duration::from_secs(10);
/// Events a reconnecting client can replay before it needs a snapshot.
pub const RETAINED: usize = 64;

/// One numbered change. `data` is the JSON body sent to clients.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq: u64,
    pub name: &'static str,
    pub data: Value,
}

struct Inner {
    seq: u64,
    tasks: BTreeMap<String, Task>,
    observed_at: Option<SystemTime>,
    error: Option<ReadError>,
    log: VecDeque<Arc<Event>>,
    sampling: bool,
}

pub struct Hub {
    epoch: String,
    inner: Mutex<Inner>,
    events: broadcast::Sender<Arc<Event>>,
    /// Serializes readings so an older one never overwrites a newer one.
    gate: tokio::sync::Mutex<Option<tokio::time::Instant>>,
}

/// Where a reconnecting client resumes.
pub enum Resume {
    Replay {
        through: u64,
        events: Vec<Arc<Event>>,
    },
    Snapshot,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new(random_epoch())
    }
}

fn random_epoch() -> String {
    let mut bytes = [0u8; 8];
    // Without randomness, fall back to the clock; the epoch is not a secret.
    if File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_err()
    {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        bytes = (nanos as u64).to_be_bytes();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Hub {
    pub fn new(epoch: String) -> Self {
        let (events, _) = broadcast::channel(RETAINED);
        Self {
            epoch,
            inner: Mutex::new(Inner {
                seq: 0,
                tasks: BTreeMap::new(),
                observed_at: None,
                error: None,
                log: VecDeque::new(),
                sampling: false,
            }),
            events,
            gate: tokio::sync::Mutex::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    /// The full state for a new client or after a gap.
    pub fn snapshot(&self) -> Event {
        let inner = self.lock();
        Event {
            seq: inner.seq,
            name: "snapshot",
            data: json!({
                "epoch": self.epoch,
                "observed_at": inner.observed_at.map(rfc3339),
                "error": inner.error,
                "tasks": inner.tasks.values().collect::<Vec<_>>(),
            }),
        }
    }

    pub fn tasks(&self) -> (Vec<Task>, Option<SystemTime>, Option<ReadError>) {
        let inner = self.lock();
        let tasks = inner.tasks.values().cloned().collect();
        (tasks, inner.observed_at, inner.error)
    }

    pub fn receiver(&self) -> broadcast::Receiver<Arc<Event>> {
        self.events.subscribe()
    }

    /// Missed events if `last_id` is from this process and still retained.
    pub fn resume(&self, last_id: Option<&str>) -> Resume {
        let Some((epoch, seq)) = last_id.and_then(|id| id.split_once('-')) else {
            return Resume::Snapshot;
        };
        let Ok(seq) = seq.parse::<u64>() else {
            return Resume::Snapshot;
        };
        let inner = self.lock();
        let oldest = inner.log.front().map_or(inner.seq + 1, |e| e.seq);
        if epoch != self.epoch || seq > inner.seq || seq + 1 < oldest {
            return Resume::Snapshot;
        }
        Resume::Replay {
            through: inner.seq,
            events: inner.log.iter().filter(|e| e.seq > seq).cloned().collect(),
        }
    }

    /// Only the first receiver starts a loop.
    pub(crate) fn start_sampling(&self) -> bool {
        !std::mem::replace(&mut self.lock().sampling, true)
    }

    /// Called by the sampling loop; stops it when nobody listens.
    pub fn keep_sampling(&self) -> bool {
        let mut inner = self.lock();
        inner.sampling = self.events.receiver_count() > 0;
        inner.sampling
    }

    /// Whether running or paused work calls for the short interval.
    pub fn busy(&self) -> bool {
        self.lock().tasks.values().any(|t| t.state.is_active())
    }

    pub async fn sample(&self, runner: &impl Runner) {
        self.refresh(runner, Duration::ZERO).await;
    }

    /// Check freshness inside the gate so concurrent callers share even a slow read.
    pub(crate) async fn refresh(&self, runner: &impl Runner, max_age: Duration) {
        let asked = tokio::time::Instant::now();
        let mut last = self.gate.lock().await;
        if last.is_some_and(|at| at > asked || at.elapsed() < max_age) {
            return;
        }
        let now = SystemTime::now();
        let status = runner.run(Query::TaskStatus).await;
        let mut fresh = task::parse(status.capture());
        if let Ok(tasks) = &mut fresh {
            let owned = |t: &Task| t.state.is_active() && task::unit_name(t).is_some();
            let units = if tasks.iter().any(owned) {
                task::units(runner.run(Query::TaskUnits).await.capture())
            } else {
                Ok(Default::default())
            };
            let earlier = self.lock();
            for t in tasks.iter_mut() {
                // A new TRIM reuses the pool's ID, not the previous unit's origin.
                let previous = earlier
                    .tasks
                    .get(&t.id)
                    .filter(|old| old.state.is_active() || !t.state.is_active());
                task::attribute(t, &units, previous.map(|e| &e.origin));
            }
        }
        self.apply(fresh, now);
        *last = Some(tokio::time::Instant::now());
    }

    /// Merge a reading and publish what changed.
    pub fn apply(&self, reading: Result<Vec<Task>, ReadError>, now: SystemTime) {
        let mut inner = self.lock();
        let mut changes: Vec<(&'static str, Value)> = Vec::new();
        match reading {
            Ok(fresh) => {
                let old = std::mem::take(&mut inner.tasks);
                let mut next = BTreeMap::new();
                for mut task in fresh {
                    if let Some(earlier) = old.get(&task.id) {
                        rate(&mut task, earlier, inner.observed_at, now);
                    }
                    next.insert(task.id.clone(), task);
                }
                for (id, earlier) in &old {
                    if next.contains_key(id) {
                        continue;
                    }
                    if earlier.state.is_active() {
                        // Vanished without a terminal state: never report success.
                        let mut gone = earlier.clone();
                        gone.state = State::Unknown;
                        gone.stale = false;
                        gone.rate_bytes_per_second = None;
                        gone.eta_seconds = None;
                        next.insert(id.clone(), gone);
                    } else {
                        changes.push(("removed", json!({ "id": id })));
                    }
                }
                for (id, task) in &next {
                    if old.get(id) != Some(task) {
                        changes.push(("task", json!(task)));
                    }
                }
                inner.tasks = next;
                if inner.error.take().is_some() {
                    changes.push((
                        "status",
                        json!({ "error": null, "observed_at": rfc3339(now) }),
                    ));
                }
                inner.observed_at = Some(now);
            }
            Err(error) => {
                for task in inner.tasks.values_mut() {
                    if !task.stale {
                        task.stale = true;
                        task.rate_bytes_per_second = None;
                        task.eta_seconds = None;
                        changes.push(("task", json!(task)));
                    }
                }
                if inner.error != Some(error) {
                    inner.error = Some(error);
                    changes.push((
                        "status",
                        json!({ "error": error, "observed_at": inner.observed_at.map(rfc3339) }),
                    ));
                }
            }
        }
        for (name, data) in changes {
            inner.seq += 1;
            let event = Arc::new(Event {
                seq: inner.seq,
                name,
                data,
            });
            if inner.log.len() == RETAINED {
                inner.log.pop_front();
            }
            inner.log.push_back(event.clone());
            // No receivers is fine; the log keeps the event for replay.
            let _ = self.events.send(event);
        }
    }

    /// `<epoch>-<seq>`, the SSE event ID.
    pub fn id(&self, seq: u64) -> String {
        format!("{}-{seq}", self.epoch)
    }
}

/// Rate and ETA from two readings of the same running task.
fn rate(task: &mut Task, old: &Task, before: Option<SystemTime>, now: SystemTime) {
    let Some(elapsed) = before.and_then(|b| now.duration_since(b).ok()) else {
        return;
    };
    if task.state != State::Running
        || old.state != State::Running
        || old.stale
        || elapsed.is_zero()
        || task.total_bytes == 0
    {
        return;
    }
    let Some(done) = task.done_bytes.checked_sub(old.done_bytes) else {
        return;
    };
    let per_second = (done as f64 / elapsed.as_secs_f64()) as u64;
    task.rate_bytes_per_second = Some(per_second);
    task.eta_seconds =
        (per_second > 0).then(|| task.total_bytes.saturating_sub(task.done_bytes) / per_second);
}
