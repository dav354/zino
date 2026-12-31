//! Scrub, resilver and TRIM tasks derived from native state (ADR 0016).
//!
//! Identity comes only from the host, so a restarted process names running
//! work as before. This module never executes commands.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize, Serializer};

use crate::format::rfc3339;
use crate::native::NativeText;
use crate::zpool::{Beside, Capture, Object, ReadError, decimal, decode_status, unique_objects};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Scrub,
    Resilver,
    Trim,
    /// A RAIDZ VDEV that takes in another disk.
    Expansion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Paused,
    Completed,
    Cancelled,
    /// The work vanished or reported a state Zino does not know.
    Unknown,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Unknown => "unknown",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Paused)
    }
}

/// Who started the work, as far as the evidence goes. Never an actor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", content = "unit", rename_all = "snake_case")]
pub enum Origin {
    /// A matching systemd unit was active while the work ran, or the journal shows its start.
    Unit(String),
    /// No Zino or unit evidence; the initiator is unknown.
    External,
    /// Unit state could not be read.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Task {
    pub id: String,
    pub kind: Kind,
    pub pool: String,
    #[serde(serialize_with = "crate::format::decimal_string")]
    pub pool_guid: u64,
    pub state: State,
    pub origin: Origin,
    /// Always unknown: no readable source names the initiator (ADR 0016).
    pub actor: Option<String>,
    #[serde(serialize_with = "time")]
    pub started_at: Option<u64>,
    #[serde(serialize_with = "time")]
    pub paused_at: Option<u64>,
    #[serde(serialize_with = "time")]
    pub ended_at: Option<u64>,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub errors: Option<u64>,
    pub rate_bytes_per_second: Option<u64>,
    pub eta_seconds: Option<u64>,
    /// The last reading failed; this is the last known state.
    pub stale: bool,
}

/// A change applied through Zino. It never holds a secret or a typed value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Operation {
    pub id: String,
    pub label: String,
    /// The pool or dataset it was planned for.
    pub target: String,
    pub account: String,
    /// The native work that it starts, if any.
    #[serde(skip)]
    pub starts: Option<Kind>,
    pub outcome: Outcome,
    /// What went wrong; empty otherwise.
    pub note: String,
    /// What the native command said about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeText>,
    #[serde(serialize_with = "time")]
    pub started_at: Option<u64>,
    #[serde(serialize_with = "time")]
    pub ended_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Running,
    Completed,
    Failed,
    /// The operator stopped it.
    Cancelled,
    /// Nobody knows whether the command ran.
    #[default]
    Unknown,
}

impl Operation {
    /// Whether this change started `task`: the same work on the same pool, begun while the
    /// command ran. A command that resumes paused work did not start it.
    pub fn started(&self, task: &Task) -> bool {
        self.outcome == Outcome::Completed
            && self.starts == Some(task.kind)
            && self.target == task.pool
            && task.started_at.is_some()
            && self.started_at <= task.started_at
            && task.started_at <= self.ended_at
    }
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Unknown => "unknown",
        }
    }
}

fn time<S: Serializer>(value: &Option<u64>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(secs) => serializer.collect_str(&rfc3339(UNIX_EPOCH + Duration::from_secs(*secs))),
        None => serializer.serialize_none(),
    }
}

#[derive(Deserialize)]
struct PoolStatus {
    name: String,
    pool_guid: String,
    scan_stats: Option<Object<Scan>>,
    error_count: Option<String>,
    raidz_expand_stats: Option<Object<Expand>>,
    checkpoint_stats: Option<Object<CheckpointStats>>,
    #[serde(deserialize_with = "unique_objects")]
    vdevs: BTreeMap<String, Node>,
    #[serde(flatten)]
    beside: Beside<Node>,
}

/// A scrub or resilver fills every field but `rebuild_stats`. A sequential
/// rebuild (`zpool replace -s`) fills only that one unless a scan ran before.
#[derive(Deserialize)]
struct Scan {
    function: Option<String>,
    state: Option<String>,
    start_time: Option<String>,
    end_time: Option<String>,
    to_examine: Option<String>,
    issued: Option<String>,
    errors: Option<String>,
    scrub_pause: Option<String>,
    #[serde(default, deserialize_with = "unique_objects")]
    rebuild_stats: BTreeMap<String, Rebuild>,
}

#[derive(Deserialize)]
struct Expand {
    state: String,
    start_time: String,
    end_time: String,
    to_reflow: String,
    reflowed: String,
    waiting_for_resilver: String,
}

#[derive(Deserialize)]
struct CheckpointStats {
    state: String,
    start_time: String,
    space: String,
}

#[derive(Deserialize)]
struct Rebuild {
    state: String,
}

#[derive(Deserialize)]
struct Node {
    name: String,
    guid: String,
    vdev_type: String,
    trim_state: Option<String>,
    trim_notsup: Option<String>,
    trimmed: Option<String>,
    to_trim: Option<String>,
    trim_time: Option<String>,
    #[serde(default, deserialize_with = "unique_objects")]
    vdevs: BTreeMap<String, Node>,
}

/// The tasks of every readable pool, and the pools that could not be read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reading {
    pub tasks: Vec<Task>,
    pub errors: BTreeMap<String, ReadError>,
    /// What else native status says about each readable pool.
    pub facts: BTreeMap<String, Facts>,
}

/// Decode `zpool status -jpt`. Origins start as unknown; see [`attribute`].
pub fn parse(capture: Capture<'_>) -> Result<Reading, ReadError> {
    let mut reading = Reading::default();
    for (name, pool) in pools(capture)? {
        match pool {
            Ok(pool) => {
                reading.facts.insert(name, pool.facts);
                reading.tasks.extend(pool.tasks);
            }
            Err(error) => {
                reading.errors.insert(name, error);
            }
        }
    }
    Ok(reading)
}

/// Conditions of a pool that need attention without being work.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// Whether the pool lists data errors.
    pub damaged: bool,
    /// Whether a disk of the pool supports TRIM.
    pub trims: bool,
    pub checkpoint: Option<Checkpoint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub since: Option<u64>,
    /// Space that stays occupied until the checkpoint is discarded.
    pub bytes: u64,
}

/// One imported pool and the work native status reports for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolTasks {
    pub guid: u64,
    pub facts: Facts,
    pub tasks: Vec<Task>,
}

/// Every imported pool by name, also those without work, from `zpool status -jpt`.
pub fn pools(
    capture: Capture<'_>,
) -> Result<BTreeMap<String, Result<PoolTasks, ReadError>>, ReadError> {
    decode_status(capture, pool_tasks)
}

fn pool_tasks(
    name: &str,
    mut pool: PoolStatus,
    guids: &mut BTreeSet<u64>,
) -> Result<PoolTasks, ReadError> {
    let guid = decimal(&pool.pool_guid)?;
    let root = pool
        .vdevs
        .get(name)
        .ok_or(ReadError::InconsistentIdentity)?;
    if name.trim().is_empty()
        || name != pool.name
        || pool.vdevs.len() != 1
        || root.vdev_type != "root"
        || decimal(&root.guid)? != guid
    {
        return Err(ReadError::InconsistentIdentity);
    }
    let mut tasks = Vec::new();
    if let Some(Object(scan)) = pool.scan_stats {
        tasks.extend(rebuild_task(name, guid, &scan.rebuild_stats));
        tasks.extend(scan_task(name, guid, &scan)?);
    }
    if let Some(Object(expand)) = &pool.raidz_expand_stats {
        tasks.extend(expansion_task(name, guid, expand)?);
    }
    let mut leaves = Vec::new();
    let mut trims = false;
    trim_leaves(name, root, root, guids, &mut leaves, &mut trims)?;
    // Spares hold no data and are never trimmed.
    let beside = pool.beside.classes();
    for (device, node) in beside.iter().flat_map(|(_, group)| group) {
        trim_leaves(device, node, root, guids, &mut leaves, &mut trims)?;
    }
    tasks.extend(trim_task(name, guid, &leaves)?);
    let damaged = match pool.error_count.as_deref() {
        Some(count) => decimal(count)? > 0,
        None => false,
    };
    Ok(PoolTasks {
        guid,
        facts: Facts {
            damaged,
            trims,
            checkpoint: checkpoint(pool.checkpoint_stats)?,
        },
        tasks,
    })
}

fn base(id: String, kind: Kind, pool: &str, guid: u64, state: State) -> Task {
    Task {
        id,
        kind,
        pool: pool.into(),
        pool_guid: guid,
        state,
        origin: Origin::Unknown,
        actor: None,
        started_at: None,
        paused_at: None,
        ended_at: None,
        done_bytes: 0,
        total_bytes: 0,
        errors: None,
        rate_bytes_per_second: None,
        eta_seconds: None,
        stale: false,
    }
}

/// Zero means "not set" in the native time fields.
fn moment(value: &str) -> Result<Option<u64>, ReadError> {
    match decimal(value)? {
        0 => Ok(None),
        secs @ 1..=253_402_300_799 => Ok(Some(secs)),
        _ => Err(ReadError::InvalidOutput),
    }
}

/// A sequential rebuild that may still run. Its progress is not decoded yet.
fn rebuild_task(pool: &str, guid: u64, rebuilds: &BTreeMap<String, Rebuild>) -> Option<Task> {
    let mut open = rebuilds
        .values()
        .map(|r| r.state.as_str())
        .filter(|s| !matches!(*s, "NONE" | "CANCELED" | "COMPLETE"))
        .peekable();
    open.peek()?;
    let state = if open.all(|s| s == "ACTIVE") {
        State::Running
    } else {
        State::Unknown
    };
    Some(base(
        format!("rebuild-{guid}"),
        Kind::Resilver,
        pool,
        guid,
        state,
    ))
}

fn expansion_task(pool: &str, guid: u64, expand: &Expand) -> Result<Option<Task>, ReadError> {
    if expand.state == "NONE" {
        return Ok(None);
    }
    let started = moment(&expand.start_time)?.ok_or(ReadError::InvalidOutput)?;
    let state = match (
        expand.state.as_str(),
        decimal(&expand.waiting_for_resilver)?,
    ) {
        ("SCANNING", 0) => State::Running,
        ("SCANNING", _) => State::Paused,
        ("FINISHED", _) => State::Completed,
        ("CANCELED", _) => State::Cancelled,
        _ => State::Unknown,
    };
    let id = format!("expansion-{guid}-{started}");
    let mut task = base(id, Kind::Expansion, pool, guid, state);
    task.started_at = Some(started);
    task.ended_at = moment(&expand.end_time)?.filter(|_| !state.is_active());
    task.done_bytes = decimal(&expand.reflowed)?;
    task.total_bytes = match state {
        // The first estimate includes space that was freed meanwhile.
        State::Completed => task.done_bytes,
        _ => decimal(&expand.to_reflow)?,
    };
    Ok(Some(task))
}

fn checkpoint(stats: Option<Object<CheckpointStats>>) -> Result<Option<Checkpoint>, ReadError> {
    let Some(Object(stats)) = stats.filter(|s| s.0.state != "NONE") else {
        return Ok(None);
    };
    Ok(Some(Checkpoint {
        since: moment(&stats.start_time)?,
        bytes: decimal(&stats.space)?,
    }))
}

fn scan_task(pool: &str, guid: u64, scan: &Scan) -> Result<Option<Task>, ReadError> {
    let field = |value: &Option<String>| value.clone().ok_or(ReadError::InvalidOutput);
    if scan.function.is_none() && !scan.rebuild_stats.is_empty() {
        return Ok(None);
    }
    let function = field(&scan.function)?;
    let kind = match function.as_str() {
        "SCRUB" => Kind::Scrub,
        "RESILVER" => Kind::Resilver,
        // No task kind for other scan functions yet; never guess one.
        _ => return Ok(None),
    };
    let started = moment(&field(&scan.start_time)?)?.ok_or(ReadError::InvalidOutput)?;
    let paused = match &scan.scrub_pause {
        Some(value) => moment(value)?,
        None if kind == Kind::Scrub => return Err(ReadError::InvalidOutput),
        None => None,
    };
    // Pausing leaves `state` at SCANNING; only `scrub_pause` shows it.
    let state = match (field(&scan.state)?.as_str(), paused) {
        ("SCANNING", None) => State::Running,
        ("SCANNING", Some(_)) => State::Paused,
        ("FINISHED", _) => State::Completed,
        ("CANCELED", _) => State::Cancelled,
        _ => State::Unknown,
    };
    let name = function.to_ascii_lowercase();
    let mut task = base(format!("{name}-{guid}-{started}"), kind, pool, guid, state);
    task.started_at = Some(started);
    task.paused_at = paused.filter(|_| state == State::Paused);
    task.ended_at = moment(&field(&scan.end_time)?)?.filter(|_| !state.is_active());
    task.done_bytes = decimal(&field(&scan.issued)?)?;
    task.total_bytes = decimal(&field(&scan.to_examine)?)?;
    task.errors = Some(decimal(&field(&scan.errors)?)?);
    Ok(Some(task))
}

fn trim_leaves<'a>(
    name: &str,
    node: &'a Node,
    root: &Node,
    guids: &mut BTreeSet<u64>,
    leaves: &mut Vec<(&'a str, &'a Node)>,
    trims: &mut bool,
) -> Result<(), ReadError> {
    // `zpool` describes a device named like its pool with the root's identity.
    let repeats_root = !std::ptr::eq(node, root)
        && node.vdevs.is_empty()
        && (&node.name, &node.guid, &node.vdev_type) == (&root.name, &root.guid, &root.vdev_type);
    if name != node.name || (!repeats_root && !guids.insert(decimal(&node.guid)?)) {
        return Err(ReadError::InconsistentIdentity);
    }
    if node.vdevs.is_empty() {
        if !repeats_root && matches!(node.vdev_type.as_str(), "root" | "mirror" | "replacing") {
            return Err(ReadError::InvalidOutput);
        }
        *trims |= node.trim_state.is_some() && node.trim_notsup.as_deref() != Some("1");
        if let Some(state) = node.trim_state.as_deref()
            && state != "UNTRIMMED"
            && node.trim_notsup.as_deref() != Some("1")
        {
            leaves.push((state, node));
        }
    }
    for (child_name, child) in &node.vdevs {
        trim_leaves(child_name, child, root, guids, leaves, trims)?;
    }
    Ok(())
}

/// One task per pool. TRIM has no start time, only the time of its last action.
fn trim_task(pool: &str, guid: u64, leaves: &[(&str, &Node)]) -> Result<Option<Task>, ReadError> {
    if leaves.is_empty() {
        return Ok(None);
    }
    let has = |state: &str| leaves.iter().any(|&(s, _)| s == state);
    let known = ["ACTIVE", "SUSPENDED", "COMPLETE", "CANCELED"];
    let state = if leaves.iter().any(|(s, _)| !known.contains(s)) {
        State::Unknown
    } else if has("ACTIVE") {
        State::Running
    } else if has("SUSPENDED") {
        State::Paused
    } else if has("CANCELED") {
        State::Cancelled
    } else {
        State::Completed
    };
    let mut task = base(format!("trim-{guid}"), Kind::Trim, pool, guid, state);
    let mut last = None;
    for (_, leaf) in leaves {
        let number =
            |value: &Option<String>| decimal(value.as_deref().ok_or(ReadError::InvalidOutput)?);
        task.done_bytes = task
            .done_bytes
            .checked_add(number(&leaf.trimmed)?)
            .ok_or(ReadError::InvalidOutput)?;
        task.total_bytes = task
            .total_bytes
            .checked_add(number(&leaf.to_trim)?)
            .ok_or(ReadError::InvalidOutput)?;
        last = last.max(moment(leaf.trim_time.as_deref().unwrap_or("0"))?);
    }
    match state {
        State::Paused => task.paused_at = last,
        State::Completed | State::Cancelled => task.ended_at = last,
        _ => {}
    }
    Ok(Some(task))
}

#[derive(Deserialize)]
struct Unit {
    unit: String,
    active: String,
}

/// Active unit names from `systemctl list-units --output=json`.
pub fn units(capture: Capture<'_>) -> Result<BTreeSet<String>, ReadError> {
    let (stdout, _) = capture.complete()?;
    let units: Vec<Object<Unit>> =
        serde_json::from_slice(stdout).map_err(|_| ReadError::InvalidOutput)?;
    Ok(units
        .into_iter()
        .map(|Object(unit)| unit)
        .filter(|unit| unit.active == "active")
        .map(|unit| unit.unit)
        .collect())
}

/// The Debian unit that would run this work, e.g. `zfs-scrub@tank.service`.
pub fn unit_name(task: &Task) -> Option<String> {
    let template = match task.kind {
        Kind::Scrub => "zfs-scrub",
        Kind::Trim => "zfs-trim",
        Kind::Resilver | Kind::Expansion => return None,
    };
    Some(format!("{template}@{}.service", task.pool))
}

/// Name an active matching unit as the origin; otherwise keep earlier evidence.
pub fn attribute(
    task: &mut Task,
    units: &Result<BTreeSet<String>, ReadError>,
    earlier: Option<&Origin>,
) {
    let unit = unit_name(task);
    task.origin = match (units, unit) {
        (Ok(active), Some(unit)) if task.state.is_active() && active.contains(&unit) => {
            Origin::Unit(unit)
        }
        _ if matches!(earlier, Some(Origin::Unit(_))) => {
            earlier.cloned().unwrap_or(Origin::Unknown)
        }
        (Ok(_), _) => Origin::External,
        (Err(_), _) => Origin::Unknown,
    };
}

/// How long after its start a unit may need until the pool reports the scrub.
const LAUNCH: u64 = 60;

/// The unit that started this work, if the journal shows that it had just started and not ended.
pub fn starter(task: &Task, history: &[Entry]) -> Option<Origin> {
    let (unit, began) = (unit_name(task)?, task.started_at?);
    let second = |entry: &Entry| entry.time / 1_000_000;
    let starts = |entry: &Entry| entry.message == "Started";
    // The pool tells only the second. An end in the same one belongs to a very short scrub.
    let before = |e: &Entry| second(e) < began || second(e) == began && starts(e);
    let last = history
        .iter()
        .rfind(|e| e.unit.as_ref() == Some(&unit) && before(e))?;
    let launched = starts(last) && began - second(last) <= LAUNCH;
    launched.then_some(Origin::Unit(unit))
}

/// One journal line about scrub or TRIM work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    #[serde(serialize_with = "micros")]
    pub time: u64,
    pub source: &'static str,
    pub message: String,
    pub unit: Option<String>,
    /// ZED event class, e.g. `scrub_start`.
    pub class: Option<String>,
    /// Pool name as ZED reports it; ZED lines carry no GUID.
    pub pool: Option<String>,
}

fn micros<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(&rfc3339(UNIX_EPOCH + Duration::from_micros(*value)))
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "__REALTIME_TIMESTAMP")]
    time: String,
    #[serde(rename = "MESSAGE", default)]
    message: serde_json::Value,
    #[serde(rename = "_UID")]
    uid: Option<String>,
    #[serde(rename = "_PID")]
    pid: Option<String>,
    #[serde(rename = "MESSAGE_ID")]
    message_id: Option<String>,
    #[serde(rename = "UNIT", default)]
    unit: Option<String>,
}

/// Decode `journalctl -o json`. Binary or array messages are skipped.
pub fn history(zed: Capture<'_>, units: Capture<'_>) -> Result<Vec<Entry>, ReadError> {
    let mut entries = Vec::new();
    for (source, capture) in [("zed", zed), ("systemd", units)] {
        let (stdout, _) = capture.complete()?;
        let text = std::str::from_utf8(stdout).map_err(|_| ReadError::InvalidOutput)?;
        for line in text.lines().filter(|l| !l.is_empty()) {
            let Object(line) =
                serde_json::from_str::<Object<Line>>(line).map_err(|_| ReadError::InvalidOutput)?;
            // Journal tags are caller-controlled. Never forward a free-form MESSAGE.
            if line.uid.as_deref() != Some("0") {
                continue;
            }
            let time = decimal(&line.time)?;
            if source == "zed" {
                if let Some(entry) = line.message.as_str().and_then(|msg| zed_event(time, msg)) {
                    entries.push(entry);
                }
            } else if line.pid.as_deref() == Some("1")
                && let Some(unit) = line.unit
                && (unit.starts_with("zfs-scrub@") || unit.starts_with("zfs-trim@"))
                && unit.ends_with(".service")
            {
                let message = match line.message_id.as_deref() {
                    Some("39f53479d3a045ac8e11786248231fbf") => "Started",
                    Some("de5b426a63be47a7b6ac3eaac82e2f6f") => "Stopping",
                    Some("9d1aaa27d60140bd96365438aad20286") => "Stopped",
                    Some("7ad2d189f7e94e70a38c781354912448") => "Deactivated",
                    Some("d9b373ed55a64feb8242e02dbe79a49c") => "Failed",
                    _ => continue,
                };
                entries.push(Entry {
                    time,
                    source,
                    message: message.into(),
                    unit: Some(unit),
                    class: None,
                    pool: None,
                });
            }
        }
    }
    entries.sort_by_key(|e| e.time);
    Ok(entries)
}

/// `eid=51 class=scrub_start pool='tank' …` from ZED's all-syslog zedlet.
fn zed_event(time: u64, message: &str) -> Option<Entry> {
    let (eid, rest) = message.strip_prefix("eid=")?.split_once(" class=")?;
    let id = decimal(eid).ok()?;
    let (class, rest) = rest.split_once(" pool='")?;
    let (pool, _) = rest.split_once('\'')?;
    if !matches!(
        class,
        "scrub_start"
            | "scrub_paused"
            | "scrub_resume"
            | "scrub_finish"
            | "scrub_abort"
            | "trim_start"
            | "trim_suspend"
            | "trim_resume"
            | "trim_finish"
            | "trim_cancel"
            | "resilver_start"
            | "resilver_finish"
    ) || pool.is_empty()
        || pool.chars().any(char::is_control)
    {
        return None;
    }
    Some(Entry {
        time,
        source: "zed",
        message: format!("eid={id} class={class}"),
        unit: None,
        class: Some(class.into()),
        pool: Some(pool.into()),
    })
}
