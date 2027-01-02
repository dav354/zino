//! One sampler per `serve` process and the events it sends to subscribers.
//!
//! Nothing is stored durably. After a gap or a restart a client gets a
//! snapshot built from a fresh reading (ADR 0016).

use std::collections::{BTreeMap, VecDeque};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::mem;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::time::Instant;

use crate::locked;
use zino_core::change::Job;
use zino_core::format::rfc3339;
use zino_core::native::NativeText;
use zino_core::query::{Query, Runner};
use zino_core::task::{self, Facts, Kind, Operation, Origin, Outcome, Reading, State, Task};
use zino_core::zpool::{Capture, ReadError};
use zino_system::metrics::unix_now;

/// Sampling interval while work is running, and otherwise.
pub const BUSY: Duration = Duration::from_secs(2);
pub const IDLE: Duration = Duration::from_secs(10);
/// Events a reconnecting client can replay before it needs a snapshot.
pub const RETAINED: usize = 64;
/// Results of Zino operations kept until `serve` ends.
pub const OPERATIONS: usize = 100;

/// One numbered change. `data` is the JSON body sent to clients.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq: u64,
    pub name: &'static str,
    pub data: Value,
}

#[derive(Default)]
struct Inner {
    seq: u64,
    tasks: BTreeMap<String, Task>,
    observed_at: Option<SystemTime>,
    error: Option<ReadError>,
    /// Pools the last good reading could not describe.
    pool_errors: BTreeMap<String, ReadError>,
    facts: BTreeMap<String, Facts>,
    /// Changes applied through Zino, oldest first.
    operations: VecDeque<Operation>,
    started: u64,
    log: VecDeque<Arc<Event>>,
    sampling: bool,
}

impl Inner {
    fn push(&mut self, operation: Operation) {
        if self.operations.len() == OPERATIONS {
            self.operations.pop_front();
        }
        self.operations.push_back(operation);
    }
}

fn capitalized(label: &str) -> String {
    let mut letters = label.chars();
    let first = letters.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

pub struct Hub {
    epoch: String,
    inner: Mutex<Inner>,
    events: broadcast::Sender<Arc<Event>>,
    /// Serializes readings so an older one never overwrites a newer one.
    gate: tokio::sync::Mutex<Option<Instant>>,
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

/// The epoch only tells one start of the server from another and is no secret.
fn random_epoch() -> String {
    format!("{:016x}", RandomState::new().build_hasher().finish())
}

impl Hub {
    pub fn new(epoch: String) -> Self {
        let (events, _) = broadcast::channel(RETAINED);
        Self {
            epoch,
            inner: Mutex::default(),
            events,
            gate: tokio::sync::Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        locked(&self.inner)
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
                "pool_errors": inner.pool_errors,
                "tasks": inner.tasks.values().collect::<Vec<_>>(),
                "operations": inner.operations,
            }),
        }
    }

    pub fn tasks(&self) -> (Vec<Task>, Option<SystemTime>, Option<ReadError>) {
        let inner = self.lock();
        let tasks = inner.tasks.values().cloned().collect();
        (tasks, inner.observed_at, inner.error)
    }

    /// Pools whose tasks are unknown although the reading succeeded.
    pub fn pool_errors(&self) -> BTreeMap<String, ReadError> {
        self.lock().pool_errors.clone()
    }

    /// What the last good reading says about each pool besides its tasks.
    pub fn facts(&self) -> BTreeMap<String, Facts> {
        self.lock().facts.clone()
    }

    pub fn facts_of(&self, pool: &str) -> Facts {
        self.lock().facts.get(pool).cloned().unwrap_or_default()
    }

    pub fn operations(&self) -> Vec<Operation> {
        self.lock().operations.iter().cloned().collect()
    }

    /// Record that `account` applied a change. The result follows through the guard.
    /// `starts` names the native work that it starts.
    pub(crate) fn begin(
        self: &Arc<Self>,
        label: &str,
        target: &str,
        account: &str,
        starts: Option<Kind>,
    ) -> Underway {
        let mut inner = self.lock();
        inner.started += 1;
        let operation = Operation {
            id: format!("zino-{}-{}", self.epoch, inner.started),
            label: capitalized(label),
            target: target.into(),
            account: account.into(),
            starts,
            outcome: Outcome::Running,
            note: String::new(),
            native: None,
            started_at: Some(unix_now()),
            ended_at: None,
        };
        inner.push(operation.clone());
        self.publish(&mut inner, "operation", json!(operation));
        Underway {
            hub: self.clone(),
            id: operation.id,
            result: (Outcome::Unknown, String::new(), None),
        }
    }

    /// Show work on files that the helper reports, once per job.
    pub(crate) fn job(&self, job: &Job, label: &str, account: String) {
        let (outcome, note) = crate::messages::job(job);
        let operation = Operation {
            id: format!("job-{}", job.id),
            label: capitalized(label),
            target: job.work.dataset.name.clone(),
            account,
            starts: None,
            outcome,
            note,
            native: job.native.clone(),
            started_at: Some(job.id / 1000),
            ended_at: job.ended_at,
        };
        let mut inner = self.lock();
        match inner.operations.iter_mut().find(|o| o.id == operation.id) {
            Some(known) if *known == operation => return,
            Some(known) => *known = operation.clone(),
            None => inner.push(operation.clone()),
        }
        self.publish(&mut inner, "operation", json!(operation));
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
        !mem::replace(&mut self.lock().sampling, true)
    }

    /// Called by the sampling loop; stops it when nobody listens.
    pub fn keep_sampling(&self) -> bool {
        let mut inner = self.lock();
        inner.sampling = self.events.receiver_count() > 0;
        inner.sampling
    }

    /// Whether running work calls for the short interval.
    pub fn busy(&self) -> bool {
        self.lock()
            .tasks
            .values()
            .any(|t| t.state == State::Running)
    }

    pub async fn sample(&self, runner: &impl Runner) {
        self.refresh(runner, Duration::ZERO).await;
    }

    /// Check freshness inside the gate so concurrent callers share even a slow read.
    pub(crate) async fn refresh(&self, runner: &impl Runner, max_age: Duration) {
        let asked = Instant::now();
        let mut last = self.gate.lock().await;
        if last.is_some_and(|at| at > asked || at.elapsed() < max_age) {
            return;
        }
        let now = SystemTime::now();
        let status = runner.run(Query::TaskStatus).await;
        let mut fresh = task::parse(status.capture());
        if let Ok(Reading { tasks, .. }) = &mut fresh {
            let owned = |t: &Task| t.state.is_active() && task::unit_name(t).is_some();
            let units = if tasks.iter().any(owned) {
                task::units(runner.run(Query::TaskUnits).await.capture())
            } else {
                Ok(Default::default())
            };
            let mut unexplained = Vec::new();
            for t in tasks.iter_mut() {
                let earlier = self.lock();
                // A new TRIM reuses the pool's ID, not the previous unit's origin.
                let previous = earlier
                    .tasks
                    .get(&t.id)
                    .filter(|old| old.state.is_active() || !t.state.is_active());
                task::attribute(t, &units, previous.map(|e| &e.origin));
                let started = t.started_at.is_some() && task::unit_name(t).is_some();
                if started
                    && !matches!(t.origin, Origin::Unit(_))
                    && !earlier.tasks.contains_key(&t.id)
                {
                    unexplained.push(t);
                }
            }
            // Its unit may have ended before this server looked. Once per scrub is enough.
            if !unexplained.is_empty() {
                let lines = runner.run(Query::UnitHistory).await;
                let none = Capture::Success {
                    stdout: b"",
                    stderr: b"",
                };
                let history = task::history(none, lines.capture()).unwrap_or_default();
                for t in unexplained {
                    if let Some(origin) = task::starter(t, &history) {
                        t.origin = origin;
                    }
                }
            }
        }
        self.apply(fresh, now);
        *last = Some(Instant::now());
    }

    /// Merge a reading and publish what changed.
    pub fn apply(&self, reading: Result<Reading, ReadError>, now: SystemTime) {
        let mut inner = self.lock();
        let mut changes: Vec<(&'static str, Value)> = Vec::new();
        match reading {
            Ok(Reading {
                tasks: fresh,
                errors,
                facts,
            }) => {
                inner.facts = facts;
                let old = mem::take(&mut inner.tasks);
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
                    if errors.contains_key(&earlier.pool) {
                        next.insert(id.clone(), stale(earlier));
                    } else if earlier.state.is_active() {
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
                if inner.error.take().is_some() || inner.pool_errors != errors {
                    changes.push((
                        "status",
                        json!({ "error": null, "pool_errors": errors, "observed_at": rfc3339(now) }),
                    ));
                }
                inner.pool_errors = errors;
                inner.observed_at = Some(now);
            }
            Err(error) => {
                for task in inner.tasks.values_mut() {
                    if !task.stale {
                        *task = stale(task);
                        changes.push(("task", json!(task)));
                    }
                }
                inner.pool_errors.clear();
                inner.facts.clear();
                if inner.error != Some(error) {
                    inner.error = Some(error);
                    changes.push((
                        "status",
                        json!({ "error": error, "pool_errors": {}, "observed_at": inner.observed_at.map(rfc3339) }),
                    ));
                }
            }
        }
        for (name, data) in changes {
            self.publish(&mut inner, name, data);
        }
    }

    fn publish(&self, inner: &mut Inner, name: &'static str, data: Value) {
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

    /// What needs attention changed. The task list says how.
    pub(crate) fn attention(&self) {
        self.publish(&mut self.lock(), "attention", json!({}));
    }

    /// `<epoch>-<seq>`, the SSE event ID.
    pub fn id(&self, seq: u64) -> String {
        format!("{}-{seq}", self.epoch)
    }
}

/// A change that was sent. If its request ends early, the outcome stays unknown.
pub(crate) struct Underway {
    hub: Arc<Hub>,
    id: String,
    result: (Outcome, String, Option<NativeText>),
}

impl Underway {
    pub(crate) fn finish(mut self, outcome: Outcome, note: String, native: Option<NativeText>) {
        self.result = (outcome, note, native);
    }
}

impl Drop for Underway {
    fn drop(&mut self) {
        let mut inner = self.hub.lock();
        // A hundred newer ones may have displaced it.
        let Some(operation) = inner.operations.iter_mut().find(|o| o.id == self.id) else {
            return;
        };
        (operation.outcome, operation.note, operation.native) = mem::take(&mut self.result);
        operation.ended_at = Some(unix_now());
        let data = json!(operation);
        self.hub.publish(&mut inner, "operation", data);
    }
}

/// The last known state of a task that could not be read again.
fn stale(task: &Task) -> Task {
    Task {
        stale: true,
        rate_bytes_per_second: None,
        eta_seconds: None,
        ..task.clone()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_abandoned_change_ends_unknown_and_old_ones_make_room() {
        let hub = Arc::new(Hub::default());
        drop(hub.begin("snapshot tank@a", "tank", "alice", None));
        let only = &hub.operations()[0];
        assert_eq!(
            (only.label.as_str(), only.outcome),
            ("Snapshot tank@a", Outcome::Unknown)
        );
        assert!(only.ended_at.is_some());
        let displaced = hub.begin("destroy tank/a", "tank/a", "alice", None);
        for _ in 0..OPERATIONS {
            hub.begin("start", "tank", "alice", None).finish(
                Outcome::Completed,
                String::new(),
                None,
            );
        }
        displaced.finish(Outcome::Completed, String::new(), None);
        let kept = hub.operations();
        assert_eq!(kept.len(), OPERATIONS);
        assert!(kept.iter().all(|o| o.label == "Start"));
    }
}
