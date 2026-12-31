//! What runs maintenance on this host by itself, whoever set it up (ADR 0006).
//!
//! Everything here is read without rights. A success needs evidence: systemd calls a unit
//! successful that has never run, and sanoid ends well although a snapshot failed.

use std::collections::{BTreeMap, BTreeSet};

use futures_util::future::join5;
use futures_util::{StreamExt, stream};
use serde::{Serialize, Serializer};
use serde_json::Value as Json;

use crate::change::in_subtree;
use crate::dataset;
use crate::discovery::Discovery;
use crate::query::{Query, Run, Runner, read_history};
use crate::task::{self, Entry, Kind, Task};
use crate::zpool::ReadError;
use policy::Policies;
use selftest::{Members, TESTS, Test};
use timer::{INTERVALS, JOBS, Job};

pub mod policy;
mod sanoid;
pub mod selftest;
mod smartd;
pub mod snapshots;
pub mod timer;

pub const CRON: &str = "/etc/cron.d/zfsutils-linux";
pub const SANOID: &str = "/etc/sanoid/sanoid.conf";
/// The settings that count where the other file has none.
pub const SANOID_DEFAULTS: &str = "/usr/share/sanoid/sanoid.defaults.conf";
pub const SMARTD: &str = "/etc/smartd.conf";
/// The files of `zfs-auto-snapshot`, when each runs, and the label that it gives.
const AUTO_SNAPSHOT: [(&str, &str, &str); 5] = [
    (
        "/etc/cron.d/zfs-auto-snapshot",
        "every 15 minutes",
        "frequent",
    ),
    ("/etc/cron.hourly/zfs-auto-snapshot", "hourly", "hourly"),
    ("/etc/cron.daily/zfs-auto-snapshot", "daily", "daily"),
    ("/etc/cron.weekly/zfs-auto-snapshot", "weekly", "weekly"),
    ("/etc/cron.monthly/zfs-auto-snapshot", "monthly", "monthly"),
];
const AUTO: &str = "com.sun:auto-snapshot";
pub const DAY: u64 = 24 * 60 * 60;

/// Every file that can hold a schedule.
pub fn paths() -> impl Iterator<Item = &'static str> {
    let fixed = [CRON, SANOID, SANOID_DEFAULTS, SMARTD];
    fixed
        .into_iter()
        .chain(AUTO_SNAPSHOT.map(|(path, ..)| path))
}

/// The files of [`paths`] that exist.
pub type Files = BTreeMap<&'static str, Result<String, ReadError>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Work {
    Scrub,
    Trim,
    Snapshots,
    /// sanoid takes none here, but deletes old ones.
    Pruning,
    ShortSelfTest,
    LongSelfTest,
    /// smartd plans both in one line.
    SelfTests,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Pool(String),
    Dataset {
        name: String,
        /// With everything below it; `None` if that is not certain.
        recursive: Option<bool>,
    },
    /// Every dataset that no property leaves out.
    Datasets {
        without: BTreeSet<String>,
    },
    /// The disks that the configuration of `smartd` selects.
    Disks,
    /// A disk with self-tests of Zino that is in no pool any more.
    Disk {
        name: String,
        /// The host still has it.
        there: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", content = "name", rename_all = "snake_case")]
pub enum Source {
    Timer(String),
    File(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Succeeded,
    Failed,
    /// The scan that it started is paused, by hand or because its unit was stopped.
    Paused,
    /// Someone cancelled the scan.
    Cancelled,
    /// The scrub ended and found errors, as many as [`Schedule::errors`] says.
    FoundErrors,
    /// The pool no longer tells: a later run took its place, or its status cannot be read.
    Unproven,
    /// The last date passed without a run, for example while the host was off.
    Late,
    /// It ran, but a snapshot that was due an hour ago or earlier is not there.
    Overdue,
    /// Another dataset has the name of the one that the policy was made for.
    Replaced,
    /// systemd did not start it, for example on battery power.
    Skipped,
    /// It has never run.
    Waiting,
    /// The timer is enabled but does not run.
    Stopped,
    /// Since the last start of the host nothing tells how the last run ended.
    Forgotten,
    /// The same, because the journal cannot be read.
    NoJournal,
    /// Cron keeps no result. A last run is what the pool records, whoever started it.
    NoRecord,
    /// sanoid reports success even if a snapshot fails.
    NoProof,
    /// Only the log of each disk tells.
    InDiskLog,
    /// The log of a disk names a failed self-test.
    FailedInLog,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Schedule {
    pub work: Work,
    pub target: Target,
    pub when: String,
    pub source: Source,
    #[serde(serialize_with = "seconds")]
    pub last: Option<u64>,
    #[serde(serialize_with = "seconds")]
    pub next: Option<u64>,
    pub state: State,
    /// What a scrub found, with [`State::FoundErrors`].
    pub errors: Option<u64>,
    /// Its pool or dataset is not there.
    pub missing: bool,
}

fn seconds<S: Serializer>(at: &Option<u64>, serializer: S) -> Result<S::Ok, S::Error> {
    let at = at.map(|at| std::time::UNIX_EPOCH + std::time::Duration::from_secs(at));
    at.map(crate::format::rfc3339).serialize(serializer)
}

/// What could not be read, so that some schedules may be missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Gap {
    pub what: &'static str,
    pub error: ReadError,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Schedules {
    pub schedules: Vec<Schedule>,
    /// Whether Zino can offer self-tests.
    #[serde(skip)]
    pub smartctl: bool,
    /// Whether Zino can offer snapshots.
    #[serde(skip)]
    pub sanoid: bool,
    /// By pool, the GUIDs of the members with a timer of Zino for each of [`selftest::TESTS`].
    #[serde(skip)]
    pub tested: BTreeMap<String, [Vec<String>; 2]>,
    pub gaps: Vec<Gap>,
}

/// The names on the host now.
#[derive(Debug, Clone)]
pub struct Present {
    pub pools: Result<BTreeSet<String>, ReadError>,
    /// With their GUIDs; `None` if they could not be read.
    pub datasets: Option<BTreeMap<String, u64>>,
    /// Pools that cron works on: only healthy ones.
    pub healthy: BTreeSet<String>,
    pub members: Members,
}

impl Present {
    pub fn new(found: &Discovery) -> Self {
        let pools = found.pools.as_ref();
        let healthy = pools.into_iter().flatten().filter(|p| p.health == "ONLINE");
        let datasets = found.datasets.as_ref().ok();
        Self {
            pools: match pools {
                Ok(all) => Ok(all.iter().map(|pool| pool.name.clone()).collect()),
                Err(error) => Err(*error),
            },
            datasets: datasets
                .map(|all| all.iter().map(|(name, d)| (name.clone(), d.guid)).collect()),
            healthy: healthy.map(|pool| pool.name.clone()).collect(),
            members: Members::new(found.status.as_ref().map_err(|error| *error)),
        }
    }
}

/// How long after its unit a scan starts at most, in seconds.
const START: u64 = 60;

/// How the scrub or TRIM ended that a unit began at `began`. `zpool scrub -w` also ends well when
/// someone pauses or cancels the scan, and when it found errors.
fn proven(task: Option<&Task>, began: u64) -> State {
    let Some(task) = task else {
        return State::Unproven;
    };
    // The unit waits for a scan that runs already, and resumes a paused one.
    let earlier = task.started_at.is_none_or(|at| at <= began + START);
    let ended = task.ended_at.is_none_or(|at| at >= began);
    match task.state {
        _ if task.stale || !earlier || !ended => State::Unproven,
        task::State::Running => State::Running,
        task::State::Paused => State::Paused,
        task::State::Cancelled => State::Cancelled,
        task::State::Completed if task.errors.is_some_and(|n| n > 0) => State::FoundErrors,
        task::State::Completed => State::Succeeded,
        task::State::Unknown => State::Unproven,
    }
}

impl Schedules {
    /// Compare with what the pools record of their last scrub and TRIM. That is also the last run
    /// of a job of cron, whoever started it.
    pub fn compare(&mut self, tasks: &[Task]) {
        for schedule in &mut self.schedules {
            let kind = match schedule.work {
                Work::Scrub => Kind::Scrub,
                Work::Trim => Kind::Trim,
                _ => continue,
            };
            let Target::Pool(pool) = &schedule.target else {
                continue;
            };
            let task = tasks.iter().find(|t| t.kind == kind && t.pool == *pool);
            match (schedule.state, schedule.last) {
                (State::NoRecord, _) => {
                    schedule.last = task.and_then(|task| task.started_at.or(task.ended_at));
                }
                // A pool always records its last scrub, but not every TRIM.
                (State::Succeeded, _) if kind == Kind::Trim && task.is_none() => {}
                (State::Succeeded, Some(began)) => {
                    schedule.state = proven(task, began);
                    let errors = task.and_then(|task| task.errors);
                    schedule.errors = errors.filter(|_| schedule.state == State::FoundErrors);
                }
                _ => {}
            }
        }
    }

    /// One row for each pool, and one for each disk that is gone or in no pool any more.
    fn add_self_tests(&mut self, state: &selftest::State, dates: &Run) {
        let test = state.test;
        let dates = times(dates).unwrap_or_default();
        let pools = state.pools.iter().map(|(pool, disks)| {
            let with: Vec<_> = disks.iter().filter(|disk| !disk.clean()).collect();
            (Target::Pool(pool.clone()), with, disks.len())
        });
        let former = state.former.iter().map(|(disk, there)| {
            let name = disk.name.clone();
            let target = Target::Disk {
                name,
                there: *there,
            };
            (target, vec![disk], 1)
        });
        for (target, disks, all) in pools.chain(former) {
            let Some(first) = disks.first() else {
                continue;
            };
            let timers = disks.iter().map(|disk| test.unit(&disk.name, "timer"));
            let runs: Vec<_> = timers.filter_map(|timer| dates.get(&timer)).collect();
            let same = |disk: &&selftest::Disk| disk.when() == first.when();
            let mut when = match disks.iter().all(same) {
                true => first.when().to_owned(),
                false => "at different times".into(),
            };
            if disks.len() < all {
                when = format!("{when}, on {} of {all} disks", disks.len());
            }
            if let Target::Pool(pool) = &target {
                let guids = disks.iter().flat_map(|disk| disk.guids.clone());
                self.tested.entry(pool.clone()).or_default()[test as usize] = guids.collect();
            }
            self.schedules.push(Schedule {
                work: test.work(),
                missing: matches!(target, Target::Disk { .. }),
                errors: None,
                target,
                when,
                source: Source::Timer(test.timers()),
                last: runs.iter().filter_map(|(last, _)| *last).max(),
                next: runs.iter().filter_map(|(_, next)| *next).min(),
                state: if disks.iter().any(|disk| disk.failed) {
                    State::Failed
                } else if disks.iter().any(|disk| !disk.on()) {
                    State::Stopped
                } else {
                    State::InDiskLog
                },
            });
        }
        self.sort();
    }

    fn sort(&mut self) {
        let schedules = &mut self.schedules;
        schedules.sort_by(|a, b| (&a.target, a.work).cmp(&(&b.target, b.work)));
    }

    /// `failed` tells whether the log of the disk with this GUID names a failed test of that kind.
    /// Only that counts: a unit succeeds as soon as the disk has begun.
    pub fn add_test_results(&mut self, failed: impl Fn(&str, Test) -> bool) {
        for schedule in &mut self.schedules {
            let test = TESTS.into_iter().find(|test| test.work() == schedule.work);
            let (Some(test), Target::Pool(pool)) = (test, &schedule.target) else {
                continue;
            };
            let disks = self.tested.get(pool).map(|tested| &tested[test as usize]);
            let mut disks = disks.into_iter().flatten();
            if schedule.state == State::InDiskLog && disks.any(|guid| failed(guid, test)) {
                schedule.state = State::FailedInLog;
            }
        }
    }
}

impl Schedule {
    /// Whether it concerns `dataset`.
    pub fn covers(&self, dataset: &str) -> bool {
        match &self.target {
            Target::Dataset { name, recursive } => {
                name == dataset || *recursive != Some(false) && in_subtree(dataset, name)
            }
            Target::Datasets { without } => !without.contains(dataset),
            Target::Pool(_) | Target::Disks | Target::Disk { .. } => false,
        }
    }

    /// Whether it concerns `pool` as a whole or its disks.
    pub fn maintains(&self, pool: &str) -> bool {
        matches!(&self.target, Target::Pool(name) if name == pool) || self.target == Target::Disks
    }
}

/// One unit of `systemctl show`. A property can appear several times.
struct Unit<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Unit<'a> {
    fn all(&self, key: &str) -> impl Iterator<Item = &'a str> {
        let values = self.0.iter().filter(move |(name, _)| *name == key);
        values.map(|(_, value)| *value)
    }

    fn get(&self, key: &str) -> &'a str {
        self.all(key).next().unwrap_or_default()
    }

    /// A time that `--timestamp=unix` prints, such as `@1802011`.
    fn time(&self, key: &str) -> Option<u64> {
        let seconds = self.get(key).strip_prefix('@')?.parse().ok()?;
        (seconds != 0).then_some(seconds)
    }

    fn active(&self) -> bool {
        self.get("ActiveState") == "active"
    }

    /// The paths of a list. systemd puts one with a `\` in quotes and doubles it there.
    fn paths(&self, key: &str) -> Vec<String> {
        let (mut paths, mut path) = (Vec::new(), String::new());
        let mut quoted = false;
        let mut text = self.get(key).chars();
        while let Some(c) = text.next() {
            match c {
                '"' => quoted = !quoted,
                ' ' if !quoted => paths.push(std::mem::take(&mut path)),
                '\\' if quoted => path.extend(text.next()),
                c => path.push(c),
            }
        }
        paths.push(path);
        paths.retain(|path| !path.is_empty());
        paths
    }

    /// The calendar of a timer as the templates of OpenZFS name it, or as systemd reads it.
    fn when(&self) -> String {
        let specifications = self
            .all("TimersCalendar")
            .chain(self.all("TimersMonotonic"));
        let when = specifications.filter_map(|text| {
            let first = text.strip_prefix('{')?.split(';').next()?.trim();
            let first = first.strip_prefix("OnCalendar=").unwrap_or(first);
            let packaged = INTERVALS.into_iter().find(|i| i.calendar() == first);
            Some(packaged.map_or(first, |interval| interval.name()))
        });
        when.collect::<Vec<_>>().join(", ")
    }
}

fn units(text: &str) -> BTreeMap<&str, Unit<'_>> {
    let blocks = text.split("\n\n").map(|block| {
        let lines = block.lines().filter_map(|line| line.split_once('='));
        Unit(lines.collect())
    });
    let named = blocks.map(|unit| (unit.get("Id"), unit));
    named.filter(|(id, _)| !id.is_empty()).collect()
}

/// The last and next start by each timer.
type Times = BTreeMap<String, (Option<u64>, Option<u64>)>;

fn times(run: &Run) -> Result<Times, ReadError> {
    let timers: Vec<Json> =
        serde_json::from_str(text(run)?).map_err(|_| ReadError::InvalidOutput)?;
    let times = timers.iter().map(|timer| {
        // In microseconds. Zero, `null` and the largest number mean never.
        let time = |key: &str| {
            timer[key]
                .as_u64()
                .filter(|at| !matches!(at, 0 | &u64::MAX))
        };
        let seconds = |key: &str| time(key).map(|at| at / 1_000_000);
        let unit = timer["unit"].as_str().ok_or(ReadError::InvalidOutput)?;
        Ok((unit.to_owned(), (seconds("last"), seconds("next"))))
    });
    times.collect()
}

/// Whether the result of its service is about this timer. The weekly and the monthly one start the
/// same service, which keeps only the result of the last run.
fn latest(id: &str, timer: &Unit<'_>, units: &BTreeMap<&str, Unit<'_>>, times: &Times) -> bool {
    let started = |id: &str| times.get(id).and_then(|(last, _)| *last);
    let service = timer.get("Unit");
    let mut others = units
        .iter()
        .filter(|(other, unit)| **other != id && unit.get("Unit") == service);
    others.all(|(other, _)| started(other) <= started(id))
}

/// How the last run of a timer ended, with the time it began.
fn outcome(
    timer: &Unit<'_>,
    triggered: Option<u64>,
    service: Option<&Unit<'_>>,
    history: &Result<Vec<Entry>, ReadError>,
    now: u64,
) -> (Option<u64>, State) {
    let get = |key: &str| service.map_or("", |unit| unit.get(key));
    let time = |key: &str| service.and_then(|unit| unit.time(key));
    let began = time("ExecMainStartTimestamp");
    let last = began.or(triggered);
    let skipped = time("ConditionTimestamp").filter(|_| get("ConditionResult") == "no");
    let state = match get("ActiveState") {
        "active" | "activating" => State::Running,
        _ if skipped.is_some_and(|at| began.is_none_or(|began| at > began)) => State::Skipped,
        _ if !matches!(get("Result"), "success" | "") => State::Failed,
        _ if !timer.active() => State::Stopped,
        _ => {
            // Beyond the longest interval of the template and its delay of an hour.
            let interval = match timer.when().as_str() {
                "weekly" => Some(8 * DAY),
                "monthly" => Some(32 * DAY),
                _ => None,
            };
            let late = interval.zip(last);
            match (last, began) {
                _ if late.is_some_and(|(interval, last)| last + interval < now) => State::Late,
                (None, _) => State::Waiting,
                (_, Some(_)) => State::Succeeded,
                (Some(_), None) => forgotten(timer.get("Unit"), history),
            }
        }
    };
    (last, state)
}

/// After a restart systemd knows no result any more, but the journal may.
fn forgotten(service: &str, history: &Result<Vec<Entry>, ReadError>) -> State {
    let Ok(entries) = history else {
        return State::NoJournal;
    };
    let mut entries = entries.iter().rev();
    let last = entries.find(|entry| entry.unit.as_deref() == Some(service));
    match last.map(|entry| entry.message.as_str()) {
        Some("Failed") => State::Failed,
        Some("Deactivated") => State::Succeeded,
        _ => State::Forgotten,
    }
}

/// When Debian's cron job runs `script`, or `None` if no line does.
fn cron(text: &str, script: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim);
    let line = lines.find(|line| !line.starts_with('#') && line.contains(script))?;
    // A name such as `@monthly` stands for all five fields.
    let count = if line.starts_with('@') { 1 } else { 5 };
    let fields: Vec<_> = line.split_whitespace().take(count).collect();
    let sunday = line.contains(r"[ $(date +\%w) -eq 0 ]");
    Some(match fields[..] {
        [minute, hour, days, "*", "*"] if sunday => {
            let which = match days {
                "1-7" => "first",
                "8-14" => "second",
                _ => return Some(fields.join(" ")),
            };
            format!("{which} Sunday of the month at {hour:0>2}:{minute:0>2}")
        }
        _ => fields.join(" "),
    })
}

/// The values of one user property by dataset, only where it is set.
type Properties = BTreeMap<String, BTreeMap<String, String>>;

fn properties(run: &Run) -> Result<Properties, ReadError> {
    let document: Json = serde_json::from_str(text(run)?).map_err(|_| ReadError::InvalidOutput)?;
    let datasets = document["datasets"].as_object();
    let datasets = datasets.ok_or(ReadError::InvalidOutput)?;
    let mut found = Properties::new();
    for (dataset, content) in datasets {
        let properties = content["properties"].as_object();
        for (name, property) in properties.ok_or(ReadError::InvalidOutput)? {
            let value = property["value"].as_str().ok_or(ReadError::InvalidOutput)?;
            if value != "-" {
                let values = found.entry(dataset.clone()).or_default();
                values.insert(name.clone(), value.to_owned());
            }
        }
    }
    Ok(found)
}

fn text(run: &Run) -> Result<&str, ReadError> {
    let (stdout, _) = run.capture().complete()?;
    std::str::from_utf8(stdout).map_err(|_| ReadError::InvalidOutput)
}

/// Read every schedule on the host. Needs no rights.
pub async fn observe(runner: &impl Runner, present: &Present, now: u64) -> Schedules {
    let (units, times, properties, files, history) = join5(
        runner.run(Query::ScheduleUnits),
        runner.run(Query::ScheduleTimes),
        runner.run(Query::ScheduleProperties),
        runner.schedule_files(),
        read_history(runner),
    )
    .await;
    let mut found = schedules(
        [&units, &times, &properties],
        &files,
        &history,
        present,
        now,
    );
    add_snapshots(&mut found, runner, [&units, &times], &history, present, now).await;
    let host = runner.self_tests(present.members.paths()).await;
    found.smartctl = host.smartctl;
    let loaded = text(&units).is_ok_and(|units| units.contains(selftest::PREFIX));
    let none = host.enabled.as_ref().is_ok_and(BTreeSet::is_empty) && !loaded;
    if !none {
        let readings = selftest::Readings {
            members: present.members.clone(),
            host,
            units: units.clone(),
        };
        for test in TESTS {
            let gap = |error| Gap {
                what: "the self-tests of disks",
                error,
            };
            match readings.state(test).map_err(gap) {
                Ok(state) => found.add_self_tests(&state, &times),
                Err(gap) if found.gaps.contains(&gap) => {}
                Err(gap) => found.gaps.push(gap),
            }
        }
    }
    found
}

/// As many datasets are read at the same time.
const AT_ONCE: usize = 4;

/// One row for each policy of Zino.
async fn add_snapshots(
    found: &mut Schedules,
    runner: &impl Runner,
    [units_run, dates]: [&Run; 2],
    history: &Result<Vec<Entry>, ReadError>,
    present: &Present,
    now: u64,
) {
    let host = runner.snapshots().await;
    found.sanoid = host.sanoid;
    let config = match &host.config {
        Ok(Some(text)) => text,
        Ok(None) => return,
        Err(error) => {
            return found.gaps.push(Gap {
                what: snapshots::CONFIG,
                error: *error,
            });
        }
    };
    let shown = text(units_run).map(units).unwrap_or_default();
    let (triggered, next) = times(dates)
        .ok()
        .and_then(|dates| dates.get(snapshots::TIMER).copied())
        .unwrap_or_default();
    let timer = shown.get(snapshots::TIMER).filter(|timer| timer.active());
    let (last, ended) = match timer {
        Some(timer) => outcome(
            timer,
            triggered,
            shown.get(snapshots::SERVICE),
            history,
            now,
        ),
        None => (triggered, State::Stopped),
    };
    let row = |name: &str, recursive, when, source, state| Schedule {
        work: Work::Snapshots,
        target: Target::Dataset {
            name: name.into(),
            recursive,
        },
        when,
        source,
        last,
        next,
        state,
        errors: None,
        missing: present
            .datasets
            .as_ref()
            .is_some_and(|all| !all.contains_key(name)),
    };
    let Some(policies) = Policies::read(config) else {
        // Changed by hand, so sanoid still follows it, but it is no longer Zino's.
        let files = runner.schedule_files().await;
        let defaults = files
            .get(SANOID_DEFAULTS)
            .and_then(|text| text.as_deref().ok());
        found.schedules.extend(
            sanoid::policies(config, defaults)
                .into_iter()
                .map(|policy| {
                    let when = policy.rule.as_ref().map(sanoid::Rule::describe);
                    let when = when.unwrap_or_else(|| format!("as {} says", snapshots::CONFIG));
                    let state = match ended {
                        State::Failed | State::Skipped | State::Running | State::Stopped => ended,
                        _ => State::NoProof,
                    };
                    let source = Source::File(snapshots::CONFIG);
                    row(&policy.dataset, policy.recursive, when, source, state)
                }),
        );
        return found.sort();
    };
    let known = |name: &str| present.datasets.as_ref().and_then(|all| all.get(name));
    let states = policies
        .iter()
        .map(async |(name, policy)| match (ended, known(name)) {
            (State::Failed | State::Skipped | State::Stopped, _) => ended,
            (_, Some(guid)) if *guid != policy.guid => State::Replaced,
            // One command takes the snapshots of a whole subtree, so the dataset speaks for all.
            (_, Some(_)) => {
                let run = runner.run(Query::Snapshots(name.into())).await;
                match dataset::snapshot_times(run.capture(), name, false) {
                    Ok(times) => {
                        let times = times.iter().map(|(name, at)| (name.as_str(), *at));
                        snapshots::proven(&policy.keep, times, host.changed, last, now)
                    }
                    Err(_) => State::NoProof,
                }
            }
            (_, None) => State::NoProof,
        });
    // Collected first, or the compiler cannot send the future to another thread.
    let states: Vec<_> = states.collect();
    let states: Vec<_> = stream::iter(states).buffered(AT_ONCE).collect().await;
    for ((name, policy), state) in policies.iter().zip(states) {
        let when = format!("keeps {}", policy.keep.words());
        let source = Source::Timer(snapshots::TIMER.into());
        found
            .schedules
            .push(row(name, Some(policy.recursive), when, source, state));
    }
    found.sort();
}

fn schedules(
    [units_run, times_run, properties_run]: [&Run; 3],
    files: &Files,
    history: &Result<Vec<Entry>, ReadError>,
    present: &Present,
    now: u64,
) -> Schedules {
    let mut found = Schedules::default();
    let gaps = &mut found.gaps;
    let mut readable = |what: &'static str, error: ReadError| gaps.push(Gap { what, error });
    let units = text(units_run).map(units);
    let units = units.unwrap_or_else(|error| {
        readable("the units of systemd", error);
        BTreeMap::new()
    });
    let times = times(times_run).unwrap_or_else(|error| {
        readable("the times of the timers", error);
        Times::new()
    });
    let properties = properties(properties_run).unwrap_or_else(|error| {
        readable("the properties that control cron jobs", error);
        Properties::new()
    });
    let active = |unit: &str| units.get(unit).is_some_and(Unit::active);
    let cron_runs = active("cron.service");
    // It works on every pool, so without their names nobody knows on which.
    if let (Err(error), Some(Ok(text)), true) = (&present.pools, files.get(CRON), cron_runs)
        && JOBS.iter().any(|job| cron(text, job.script()).is_some())
    {
        readable("the pools that Debian's cron job maintains", *error);
    }
    let mut file = |path: &'static str| match files.get(path)? {
        Ok(text) => Some(text.as_str()),
        Err(error) => {
            readable(path, *error);
            None
        }
    };
    let list = &mut found.schedules;

    for (id, timer) in units.iter().filter(|(id, _)| id.ends_with(".timer")) {
        let Some((job, pool)) = Job::of_service(timer.get("Unit")) else {
            continue;
        };
        if !timer.active() && timer.get("UnitFileState") != "enabled" {
            continue;
        }
        let latest = latest(id, timer, &units, &times);
        let service = units.get(timer.get("Unit")).filter(|_| latest);
        let (triggered, next) = times.get(*id).copied().unwrap_or_default();
        let (last, state) = match outcome(timer, triggered, service, history, now) {
            // What it finds is about the other timer.
            (last, State::Succeeded | State::Failed | State::Forgotten | State::NoJournal)
                if !latest =>
            {
                (last, State::Unproven)
            }
            found => found,
        };
        list.push(Schedule {
            work: job.work(),
            target: Target::Pool(pool.into()),
            when: timer.when(),
            source: Source::Timer((*id).into()),
            last,
            next,
            state,
            errors: None,
            missing: present
                .pools
                .as_ref()
                .is_ok_and(|pools| !pools.contains(pool)),
        });
    }

    let property = |dataset: &str, name: &str| {
        let value = properties.get(dataset).and_then(|values| values.get(name));
        value.map_or("auto", String::as_str)
    };
    let plain = |work, target, when, source| Schedule {
        work,
        target,
        when,
        source: Source::File(source),
        last: None,
        next: None,
        state: State::NoRecord,
        errors: None,
        missing: false,
    };
    if let Some(text) = file(CRON).filter(|_| cron_runs) {
        for job in JOBS {
            let Some(when) = cron(text, job.script()) else {
                continue;
            };
            for pool in &present.healthy {
                let when = match (job, property(pool, job.property())) {
                    (_, "enable") | (Job::Scrub, "auto") => when.clone(),
                    (_, "auto") => format!("{when}, if every disk is NVMe"),
                    _ => continue,
                };
                let target = Target::Pool(pool.clone());
                list.push(plain(job.work(), target, when, CRON));
            }
        }
    }

    for (path, when, label) in AUTO_SNAPSHOT {
        if file(path).filter(|_| cron_runs).is_some() {
            // One of the two is enough to leave a dataset out, in any case of letters.
            let names = [AUTO.to_owned(), format!("{AUTO}:{label}")];
            let off = |values: &BTreeMap<String, String>| {
                let mut values = names.iter().filter_map(|name| values.get(name));
                values.any(|value| value.to_ascii_lowercase().contains("false"))
            };
            let without = properties.iter().filter(|(_, values)| off(values));
            let without = without.map(|(name, _)| name.clone()).collect();
            let target = Target::Datasets { without };
            list.push(plain(Work::Snapshots, target, when.into(), path));
        }
    }

    if let (Some(text), Some(timer)) = (
        file(SANOID),
        units.get("sanoid.timer").filter(|timer| timer.active()),
    ) {
        let (triggered, next) = times.get("sanoid.timer").copied().unwrap_or_default();
        let service = units.get("sanoid.service");
        let (last, ended) = outcome(timer, triggered, service, history, now);
        let defaults = file(SANOID_DEFAULTS);
        for policy in sanoid::policies(text, defaults) {
            let work = match &policy.rule {
                Some(rule) if rule.takes => Work::Snapshots,
                Some(rule) if rule.prunes => Work::Pruning,
                Some(_) => continue,
                None => Work::Snapshots,
            };
            let when = policy.rule.as_ref().map(sanoid::Rule::describe);
            let datasets = present.datasets.as_ref();
            list.push(Schedule {
                work,
                missing: datasets.is_some_and(|all| !all.contains_key(&policy.dataset)),
                target: Target::Dataset {
                    name: policy.dataset,
                    recursive: policy.recursive,
                },
                when: when.unwrap_or_else(|| format!("as {SANOID} says")),
                source: Source::File(SANOID),
                last,
                next,
                state: match ended {
                    State::Failed | State::Skipped | State::Running => ended,
                    _ => State::NoProof,
                },
                errors: None,
            });
        }
    }

    if let Some(text) = file(SMARTD).filter(|_| active("smartmontools.service")) {
        for when in smartd::self_tests(text) {
            list.push(Schedule {
                state: State::InDiskLog,
                ..plain(Work::SelfTests, Target::Disks, when, SMARTD)
            });
        }
    }
    list.sort_by(|a, b| (&a.target, a.work).cmp(&(&b.target, b.work)));
    found
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn success(text: &str) -> Run {
        Run::Success {
            stdout: text.into(),
            stderr: Vec::new(),
        }
    }

    const NOW: u64 = 100 * DAY;

    /// The only schedule that a monthly timer for `tank` gives, started `days` ago.
    fn timer(
        timer: &str,
        days: Option<u64>,
        service: &str,
        history: &Result<Vec<Entry>, ReadError>,
    ) -> Schedule {
        let text = format!(
            "Id=zfs-scrub-monthly@tank.timer\nUnit=zfs-scrub@tank.service\n\
             TimersCalendar={{ OnCalendar=*-*-01 00:00:00 ; next_elapse=@9 }}\n{timer}\n\n\
             Id=zfs-scrub@tank.service\n{service}\n"
        );
        let present = Present {
            pools: Ok(BTreeSet::from(["tank".into()])),
            datasets: None,
            healthy: BTreeSet::new(),
            members: Members::default(),
        };
        let last = days.map_or(0, |days| (NOW - days * DAY) * 1_000_000);
        let times = json!([{"unit": "zfs-scrub-monthly@tank.timer", "last": last, "next": null}]);
        let runs = [&text, &times.to_string(), r#"{"datasets":{}}"#].map(success);
        let found = schedules(runs.each_ref(), &Files::new(), history, &present, NOW);
        assert_eq!(found.gaps, []);
        let [schedule] = found.schedules.try_into().unwrap();
        schedule
    }

    fn state(days: Option<u64>, service: &str) -> State {
        timer("ActiveState=active", days, service, &Ok(Vec::new())).state
    }

    #[test]
    fn a_success_needs_evidence() {
        let began = format!("ExecMainStartTimestamp=@{}", NOW - DAY);
        // systemd says so about every unit that has not run since the host started.
        let idle = "ActiveState=inactive\nResult=success\nConditionResult=no\n";
        assert_eq!(state(None, idle), State::Waiting);
        assert_eq!(state(Some(1), idle), State::Forgotten);
        assert_eq!(state(Some(40), idle), State::Late);
        let ran = format!("ActiveState=inactive\nConditionResult=yes\n{began}\n");
        let ended = |result: &str| state(Some(1), &format!("{ran}Result={result}"));
        assert_eq!(ended("success"), State::Succeeded);
        assert_eq!(ended("exit-code"), State::Failed);
        assert_eq!(state(Some(1), "ActiveState=active"), State::Running);
        let skipped = format!("{idle}ConditionTimestamp=@{NOW}");
        assert_eq!(state(Some(1), &skipped), State::Skipped);
    }

    #[test]
    fn a_run_is_late_after_its_interval_and_skipped_after_its_start() {
        let idle = "ActiveState=inactive\nResult=success\n";
        assert_eq!(state(Some(32), idle), State::Forgotten);
        assert_eq!(state(Some(33), idle), State::Late);
        let weekly = |days| {
            let text = "Id=zfs-scrub-weekly@tank.timer\nActiveState=active\nUnit=zfs-scrub@tank.service\n\
                 TimersCalendar={ OnCalendar=Mon *-*-* 00:00:00 ; next_elapse=@9 }\n";
            let units = units(text);
            let timer = &units["zfs-scrub-weekly@tank.timer"];
            outcome(timer, Some(NOW - days * DAY), None, &Ok(Vec::new()), NOW).1
        };
        assert_eq!([8, 9].map(weekly), [State::Forgotten, State::Late]);

        // The condition was looked at before or after the run that the unit remembers.
        let began = NOW - DAY;
        let looked = |at: u64| {
            let times = format!("ExecMainStartTimestamp=@{began}\nConditionTimestamp=@{at}");
            state(Some(1), &format!("{idle}ConditionResult=no\n{times}"))
        };
        assert_eq!(looked(began + 1), State::Skipped);
        assert_eq!([began, began - 1].map(looked), [State::Succeeded; 2]);
    }

    #[test]
    fn sanoid_takes_or_only_deletes_or_does_neither() {
        let text = "[a]\nautosnap = yes\nautoprune = yes\n[b]\nautosnap = no\nautoprune = yes\n\
                    [c]\nautosnap = no\nautoprune = no\n";
        let defaults = "[version]\nversion = 2\n[template_default]\npath =\nrecursive =\n\
                        use_template =\nskip_children =\nprocess_children_only =\nautoprune = yes\n\
                        frequently = 0\nhourly = 1\ndaily = 0\nweekly = 0\nmonthly = 0\nyearly = 0\n\
                        autosnap = 1\n";
        let files = Files::from([
            (SANOID, Ok(text.to_owned())),
            (SANOID_DEFAULTS, Ok(defaults.to_owned())),
        ]);
        let ended = |result: &str| {
            let units = format!(
                "Id=sanoid.timer\nActiveState=active\nUnit=sanoid.service\n\n\
                 Id=sanoid.service\nActiveState=inactive\nResult={result}\n\
                 ExecMainStartTimestamp=@{}\n",
                NOW - 60
            );
            let runs = [&units, "[]", r#"{"datasets":{}}"#].map(success);
            let present = Present {
                pools: Ok(BTreeSet::new()),
                datasets: None,
                healthy: BTreeSet::new(),
                members: Members::default(),
            };
            let found = schedules(runs.each_ref(), &files, &Ok(Vec::new()), &present, NOW);
            let brief = |s: &Schedule| (s.work, s.covers("a"), s.covers("b"), s.state);
            found.schedules.iter().map(brief).collect::<Vec<_>>()
        };
        for (result, state) in [("success", State::NoProof), ("exit-code", State::Failed)] {
            assert_eq!(
                ended(result),
                [
                    (Work::Snapshots, true, false, state),
                    (Work::Pruning, false, true, state)
                ]
            );
        }
    }

    #[test]
    fn a_time_is_written_as_a_date() {
        let schedule = timer("ActiveState=active", Some(1), "", &Ok(Vec::new()));
        let written = serde_json::to_value(schedule).unwrap();
        assert_eq!(written["last"], "1970-04-10T00:00:00Z");
        assert_eq!(written["next"], serde_json::Value::Null);
    }

    #[test]
    fn the_pool_says_how_a_scrub_ended() {
        let began = NOW - DAY;
        let ran = format!("Result=success\nExecMainStartTimestamp=@{began}");
        let judged = |change: &dyn Fn(&mut Task)| {
            let schedule = timer("ActiveState=active", Some(1), &ran, &Ok(Vec::new()));
            let mut found = Schedules {
                schedules: vec![schedule],
                ..Schedules::default()
            };
            let mut scan = Task {
                id: "scrub-1".into(),
                kind: Kind::Scrub,
                pool: "tank".into(),
                pool_guid: 1,
                state: task::State::Completed,
                origin: task::Origin::External,
                actor: None,
                started_at: Some(began + 2),
                paused_at: None,
                ended_at: Some(began + 900),
                done_bytes: 1,
                total_bytes: 1,
                errors: Some(0),
                rate_bytes_per_second: None,
                eta_seconds: None,
                stale: false,
            };
            change(&mut scan);
            found.compare(&[scan]);
            (found.schedules[0].state, found.schedules[0].errors)
        };
        let of = |state| judged(&|scan| scan.state = state).0;
        assert_eq!(judged(&|_| {}), (State::Succeeded, None));
        assert_eq!(
            judged(&|scan| scan.errors = Some(3)),
            (State::FoundErrors, Some(3))
        );
        assert_eq!(of(task::State::Cancelled), State::Cancelled);
        assert_eq!(of(task::State::Unknown), State::Unproven);
        let paused = |scan: &mut Task| {
            scan.state = task::State::Paused;
            scan.ended_at = None;
        };
        assert_eq!(judged(&paused).0, State::Paused);
        // It waited for a scan that ran already, or resumed a paused one.
        let waited = judged(&|scan| scan.started_at = Some(began - 9 * DAY));
        assert_eq!(waited.0, State::Succeeded);
        // Another scan, before or after it, and one of another pool, prove nothing.
        for change in [
            &|scan: &mut Task| scan.started_at = Some(began + 1000),
            &|scan: &mut Task| {
                scan.started_at = Some(began - 1000);
                scan.ended_at = Some(began - 1);
            },
            &|scan: &mut Task| scan.pool = "other".into(),
            &|scan: &mut Task| scan.kind = Kind::Resilver,
            &|scan: &mut Task| scan.kind = Kind::Trim,
            &|scan: &mut Task| scan.stale = true,
        ] as [&dyn Fn(&mut Task); 6]
        {
            assert_eq!(judged(change), (State::Unproven, None));
        }
    }

    #[test]
    fn after_a_restart_only_the_journal_knows() {
        let entry = |message: &str, unit: &str| Entry {
            time: 1,
            source: "systemd",
            message: message.into(),
            unit: Some(unit.into()),
            class: None,
            pool: None,
        };
        let (active, ended) = ("ActiveState=active", "Result=success");
        let state = |history| timer(active, Some(1), ended, &history).state;
        let ours = "zfs-scrub@tank.service";
        let other = entry("Deactivated", "zfs-scrub@b.service");
        assert_eq!(state(Ok(vec![entry("Failed", ours), other])), State::Failed);
        let ended = vec![entry("Deactivated", ours)];
        assert_eq!(state(Ok(ended)), State::Succeeded);
        assert_eq!(state(Ok(vec![entry("Started", ours)])), State::Forgotten);
        assert_eq!(state(Err(ReadError::Denied)), State::NoJournal);
    }

    #[test]
    fn a_cron_job_for_unknown_pools_is_a_gap() {
        let cron = "Id=cron.service\nActiveState=active\n";
        let runs = [cron, "[]", r#"{"datasets":{}}"#].map(success);
        let line = "24 0 8-14 * * root /usr/lib/zfs-linux/scrub";
        let files = Files::from([(CRON, Ok(line.to_owned()))]);
        let present = Present {
            pools: Err(ReadError::TimedOut),
            datasets: None,
            healthy: BTreeSet::new(),
            members: Members::default(),
        };
        let gaps = |files| schedules(runs.each_ref(), files, &Ok(Vec::new()), &present, NOW).gaps;
        let [gap] = gaps(&files).try_into().unwrap();
        assert_eq!(gap.error, ReadError::TimedOut);
        // Without such a job nothing is missing.
        assert_eq!(gaps(&Files::new()), []);
    }

    #[test]
    fn two_timers_do_not_share_one_result() {
        let began = NOW - DAY;
        let timer =
            |id: &str| format!("Id={id}\nActiveState=active\nUnit=zfs-scrub@tank.service\n\n");
        let [weekly, monthly] = ["weekly", "monthly"].map(|i| format!("zfs-scrub-{i}@tank.timer"));
        let service = format!(
            "Id=zfs-scrub@tank.service\nResult=exit-code\nExecMainStartTimestamp=@{began}\n"
        );
        let units = [timer(&weekly), timer(&monthly), service].concat();
        let states = |last: Option<u64>| {
            let at = |time: Option<u64>| time.map_or(0, |at| at * 1_000_000);
            let times = json!([
                {"unit": weekly, "last": at(Some(began)), "next": null},
                {"unit": monthly, "last": at(last), "next": null},
            ]);
            let runs = [&units, &times.to_string(), r#"{"datasets":{}}"#].map(success);
            let present = Present {
                pools: Ok(BTreeSet::from(["tank".into()])),
                datasets: None,
                healthy: BTreeSet::new(),
                members: Members::default(),
            };
            let none = Ok(Vec::new());
            let found = schedules(runs.each_ref(), &Files::new(), &none, &present, NOW);
            let mut found = found.schedules;
            found.sort_by_key(|schedule| schedule.last);
            found.iter().map(|s| (s.last, s.state)).collect::<Vec<_>>()
        };
        let failed = (Some(began), State::Failed);
        assert_eq!(states(None), [(None, State::Waiting), failed]);
        let before = Some(began - 9 * DAY);
        assert_eq!(states(before), [(before, State::Unproven), failed]);
    }

    #[test]
    fn an_enabled_timer_that_does_not_run_is_shown() {
        let stopped = "ActiveState=inactive\nUnitFileState=enabled";
        let found = timer(
            stopped,
            None,
            "ActiveState=inactive\nResult=success",
            &Ok(Vec::new()),
        );
        assert_eq!(
            (found.state, found.when.as_str()),
            (State::Stopped, "monthly")
        );
    }

    #[test]
    fn a_label_leaves_a_dataset_out_of_its_own_job_only() {
        let auto = |name: &str, value: &str| json!({ "properties": { name: { "value": value }, "x": { "value": "-" } } });
        let properties = json!({ "datasets": {
            "a": auto("com.sun:auto-snapshot:daily", "False"),
            "b": auto("com.sun:auto-snapshot", "false"),
            "c": auto("com.sun:auto-snapshot:daily", "true"),
        } });
        let cron = "Id=cron.service\nActiveState=active\n";
        let runs = [cron, "[]", &properties.to_string()].map(success);
        let files = ["/etc/cron.hourly", "/etc/cron.daily"].map(|dir| {
            AUTO_SNAPSHOT
                .iter()
                .find(|(path, ..)| path.starts_with(dir))
        });
        let files = files.map(|file| (file.unwrap().0, Ok(String::new())));
        let present = Present {
            pools: Ok(BTreeSet::new()),
            datasets: None,
            healthy: BTreeSet::new(),
            members: Members::default(),
        };
        let none = Ok(Vec::new());
        let found = schedules(runs.each_ref(), &files.into(), &none, &present, NOW);
        let covered = |when: &str| {
            let one = found.schedules.iter().find(|s| s.when == when).unwrap();
            ["a", "b", "c"].map(|dataset| one.covers(dataset))
        };
        assert_eq!(covered("hourly"), [true, false, true]);
        assert_eq!(covered("daily"), [false, false, true]);
    }

    #[test]
    fn cron_lines_other_than_debians_stay_as_they_are() {
        let line = |time: &str, rest: &str| format!("{time} root {rest} /usr/lib/zfs-linux/scrub");
        let debian = r"if [ $(date +\%w) -eq 0 ] && [ -x";
        let when = |text: &str| cron(text, Job::Scrub.script());
        assert_eq!(
            when(&line("24 0 8-14 * *", debian)).unwrap(),
            "second Sunday of the month at 00:24"
        );
        assert_eq!(when(&line("5 1 * * 6", "")).unwrap(), "5 1 * * 6");
        // Without Debian's test it runs on every one of these days.
        assert_eq!(when(&line("24 0 8-14 * *", "")).unwrap(), "24 0 8-14 * *");
        assert_eq!(when(&line("24 0 2-9 * *", debian)).unwrap(), "24 0 2-9 * *");
        assert_eq!(when(&format!("#{}", line("24 0 8-14 * *", debian))), None);
        assert_eq!(when(&line("@monthly", "")).unwrap(), "@monthly");
        assert_eq!(when(&line("@monthly", debian)).unwrap(), "@monthly");
    }

    /// Copied from systemd 262, with a unit of its own.
    #[test]
    fn a_path_with_a_backslash_is_quoted() {
        let paths = |text| Unit(vec![("DropInPaths", text)]).paths("DropInPaths");
        assert_eq!(
            paths(r#""/etc/a@b\\x2dc.d/zino.conf" /etc/a@.d/x.conf"#),
            [r"/etc/a@b\x2dc.d/zino.conf", "/etc/a@.d/x.conf"]
        );
        assert_eq!(
            paths(r"/etc/a@b\x2dc.d/zino.conf"),
            [r"/etc/a@b\x2dc.d/zino.conf"]
        );
        assert_eq!(paths(r#""/etc/my files/x""#), ["/etc/my files/x"]);
        assert!(paths("").is_empty());
    }
}
