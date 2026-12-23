//! `status`, `tasks` and `tasks follow` for an SSH session (ADR 0019).
//!
//! The same fixed queries and read models as the explorer, run as the calling
//! user without a listener or session. Data goes to `out`, diagnostics to `err`.

use std::collections::BTreeMap;
use std::future::Future;
use std::io::{self, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::broadcast::error::TryRecvError;

use zino_core::change::Setting;
use zino_core::dataset::valid_name;
use zino_core::discovery::Versions;
use zino_core::format::{duration, iec, misleading, rfc3339};
use zino_core::maintenance::{Op, valid_pool_name};
use zino_core::query::{Query, Runner, observe_pools, read_history};
use zino_core::task::{Entry, Kind, Origin, State, Task};
use zino_core::zpool::ReadError;
use zino_web::live::{self, Hub};
use zino_web::messages::{Kind as Change, describe, explain, helper_command};
use zino_web::preview::{self, Preview, Refused, Work};

/// Exit codes. Usage errors (2) are reported before any of these run.
pub const OK: u8 = 0;
pub const FAILED: u8 = 1;
/// `plan` only: the change is not possible in the current state.
pub const REFUSED: u8 = 3;
/// Journal lines shown at once; history is recent context, not a log tail.
const HISTORY_LINES: usize = 20;

/// Versions and the pool summary. Only the pool listing is required.
pub async fn status(
    runner: &impl Runner,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<u8> {
    let versions = zino_core::discovery::versions(runner.run(Query::Version).await.capture());
    let pools = observe_pools(runner).await;
    write_versions(out, &versions)?;
    writeln!(out, "Observed        {}", rfc3339(SystemTime::now()))?;
    let pools = match pools {
        Ok(pools) => pools,
        Err(error) => {
            fail(err, "cannot read imported pools", error)?;
            return Ok(FAILED);
        }
    };
    if pools.is_empty() {
        writeln!(out, "\nNo imported pools.")?;
    }
    for pool in pools {
        writeln!(out, "\n{}", clean(&pool.name))?;
        writeln!(out, "  guid       {}", pool.guid)?;
        writeln!(out, "  health     {}", clean(&pool.health))?;
        writeln!(out, "  size       {}", bytes(pool.size_bytes))?;
        writeln!(out, "  allocated  {}", bytes(pool.allocated_bytes))?;
        writeln!(out, "  free       {}", bytes(pool.free_bytes))?;
    }
    Ok(OK)
}

/// Current tasks, then a snapshot of recent journal entries.
pub async fn tasks(
    runner: &impl Runner,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<u8> {
    let hub = Hub::new("cli".into());
    hub.sample(runner).await;
    let (tasks, observed, error) = hub.tasks();
    if let Some(error) = error {
        fail(err, "cannot read task status", error)?;
        return Ok(FAILED);
    }
    writeln!(
        out,
        "Tasks observed {}",
        observed.map_or("unknown".into(), rfc3339)
    )?;
    write_tasks(out, &tasks)?;
    let pool_errors = hub.pool_errors();
    fail_pools(err, &pool_errors)?;
    match read_history(runner).await {
        Ok(entries) => {
            writeln!(
                out,
                "\nRecent journal entries, newest first (up to {HISTORY_LINES}):"
            )?;
            write_history(out, entries.iter().rev().take(HISTORY_LINES))?;
        }
        Err(error) => history_unavailable(err, error)?,
    }
    Ok(if pool_errors.is_empty() { OK } else { FAILED })
}

/// Report changes until `stop` resolves. Never controls native work.
pub async fn follow(
    runner: &impl Runner,
    out: &mut impl Write,
    err: &mut impl Write,
    stop: impl Future<Output = ()>,
) -> io::Result<u8> {
    let mut stop = std::pin::pin!(stop);
    let hub = Hub::new("cli".into());
    tokio::select! {
        () = &mut stop => return Ok(OK),
        () = hub.sample(runner) => {}
    }
    let (tasks, observed, error) = hub.tasks();
    writeln!(
        out,
        "Tasks observed {}",
        observed.map_or("unknown".into(), rfc3339)
    )?;
    // An unreadable status is not an empty host; keep sampling until it recovers.
    match error {
        Some(error) => fail(err, "cannot read task status", error)?,
        None => write_tasks(out, &tasks)?,
    }
    fail_pools(err, &hub.pool_errors())?;
    let mut states: BTreeMap<String, State> =
        tasks.iter().map(|t| (t.id.clone(), t.state)).collect();
    let mut journal = Journal::default();
    tokio::select! {
        () = &mut stop => return Ok(OK),
        shown = journal.show(runner, out, err, true) => shown?,
    }
    // Subscribe after the first reading so its events are not printed twice.
    let mut rx = hub.receiver();
    loop {
        let wait = if hub.busy() { live::BUSY } else { live::IDLE };
        tokio::select! {
            () = &mut stop => return Ok(OK),
            () = async {
                tokio::time::sleep(wait).await;
                hub.sample(runner).await;
            } => {}
        }
        let now = rfc3339(SystemTime::now());
        let (current, _, error) = hub.tasks();
        let mut lifecycle = false;
        let mut events = Vec::new();
        loop {
            match rx.try_recv() {
                Ok(event) => events.push(event),
                Err(TryRecvError::Empty | TryRecvError::Closed) => break,
                Err(TryRecvError::Lagged(_)) => {
                    let (tasks, _, _) = hub.tasks();
                    writeln!(out, "{now}  missed updates; current tasks:")?;
                    write_tasks(out, &tasks)?;
                    states = tasks.iter().map(|t| (t.id.clone(), t.state)).collect();
                    lifecycle = true;
                    events.clear();
                }
            }
        }
        // Say why progress went stale before showing the stale rows.
        events.sort_by_key(|e| e.name != "status");
        for event in events {
            match event.name {
                "task" => {
                    let id = event.data["id"].as_str().unwrap_or_default();
                    let Some(task) = current.iter().find(|t| t.id == id) else {
                        continue;
                    };
                    let previous = states.insert(task.id.clone(), task.state);
                    if previous == Some(task.state) {
                        let (progress, rate, remaining) = progress(task);
                        writeln!(
                            out,
                            "{now}  {}  progress {progress}  rate {rate}  remaining {remaining}",
                            clean(&task.id)
                        )?;
                    } else {
                        lifecycle = true;
                        let change = previous.map_or("new".into(), |p| {
                            format!("{} -> {}", p.name(), task.state.name())
                        });
                        writeln!(out, "{now}  {}  {change}", clean(&task.id))?;
                        write_task(out, task)?;
                    }
                }
                "removed" => {
                    let id = event.data["id"].as_str().unwrap_or_default();
                    states.remove(id);
                    lifecycle = true;
                    writeln!(out, "{now}  {}  no longer reported", clean(id))?;
                }
                "status" => match error {
                    Some(error) => writeln!(
                        out,
                        "{now}  task status failed: {}. {} Progress is stale until the next reading.",
                        describe(error),
                        explain(error)
                    )?,
                    None if hub.pool_errors().is_empty() => {
                        writeln!(out, "{now}  task status readable again")?
                    }
                    None => {
                        for (pool, error) in hub.pool_errors() {
                            writeln!(
                                out,
                                "{now}  task status of {} failed: {}. {}",
                                clean(&pool),
                                describe(error),
                                explain(error)
                            )?;
                        }
                    }
                },
                _ => {}
            }
        }
        if lifecycle {
            tokio::select! {
                () = &mut stop => return Ok(OK),
                shown = journal.show(runner, out, err, false) => shown?,
            }
        }
    }
}

/// Journal snapshots for `follow`, printing only entries newer than the last.
#[derive(Default)]
struct Journal {
    seen: u64,
    denied: bool,
}

impl Journal {
    async fn show(
        &mut self,
        runner: &impl Runner,
        out: &mut impl Write,
        err: &mut impl Write,
        first: bool,
    ) -> io::Result<()> {
        // A denial does not change while this process runs.
        if self.denied {
            return Ok(());
        }
        let entries = match read_history(runner).await {
            Ok(entries) => entries,
            Err(error) => {
                self.denied = error == ReadError::Denied;
                return history_unavailable(err, error);
            }
        };
        let fresh: Vec<_> = entries.iter().filter(|e| e.time > self.seen).collect();
        self.seen = entries.iter().map(|e| e.time).max().unwrap_or(self.seen);
        let start = fresh.len().saturating_sub(HISTORY_LINES);
        if first {
            writeln!(
                out,
                "\nRecent journal entries, oldest first (up to {HISTORY_LINES}):"
            )?;
        } else if fresh.is_empty() {
            return Ok(());
        } else {
            writeln!(out, "New journal entries since the last snapshot:")?;
        }
        write_history(out, fresh[start..].iter().copied())
    }
}

fn history_unavailable(err: &mut impl Write, error: ReadError) -> io::Result<()> {
    if error == ReadError::Denied {
        writeln!(
            err,
            "zino: journal history unavailable: this account cannot read the system journal. \
             Membership in systemd-journal grants it, along with all other system logs. Live tasks do not need it."
        )
    } else if error == ReadError::Unavailable {
        writeln!(err, "zino: journal history unavailable.")
    } else {
        writeln!(
            err,
            "zino: journal history unavailable: {}.",
            describe(error)
        )
    }
}

fn write_history<'e>(
    out: &mut impl Write,
    entries: impl Iterator<Item = &'e Entry>,
) -> io::Result<()> {
    let mut any = false;
    for e in entries {
        any = true;
        let subject = e.unit.as_deref().or(e.pool.as_deref()).unwrap_or("");
        let time = rfc3339(UNIX_EPOCH + Duration::from_micros(e.time));
        writeln!(
            out,
            "  {time}  {:<7}  {}  {}",
            e.source,
            clean(subject),
            clean(&e.message)
        )?;
    }
    if !any {
        writeln!(out, "  No entries.")?;
    }
    Ok(())
}

fn write_versions(out: &mut impl Write, versions: &Versions) -> io::Result<()> {
    let show = |v: &Result<String, ReadError>| match v {
        Ok(v) => clean(v),
        Err(ReadError::Unavailable) => "unavailable".into(),
        Err(e) => format!("unavailable ({})", describe(*e)),
    };
    writeln!(out, "OpenZFS tools   {}", show(&versions.userland))?;
    writeln!(out, "OpenZFS module  {}", show(&versions.module))?;
    if versions.mismatch() == Some(true) {
        writeln!(
            out,
            "                The tools and the loaded module differ."
        )?;
    }
    Ok(())
}

fn write_tasks(out: &mut impl Write, tasks: &[Task]) -> io::Result<()> {
    if tasks.is_empty() {
        return writeln!(out, "No scrub, resilver or TRIM observed.");
    }
    let mut rows: Vec<_> = tasks.iter().collect();
    rows.sort_by_key(|t| (!t.state.is_active(), std::cmp::Reverse(t.started_at)));
    for task in rows {
        writeln!(out, "\n{}", clean(&task.id))?;
        write_task(out, task)?;
    }
    Ok(())
}

fn write_task(out: &mut impl Write, task: &Task) -> io::Result<()> {
    let at = |secs: u64| rfc3339(UNIX_EPOCH + Duration::from_secs(secs));
    let kind = match task.kind {
        Kind::Scrub => "scrub",
        Kind::Resilver => "resilver",
        Kind::Trim => "TRIM",
        Kind::Expansion => "expansion",
    };
    let origin = match &task.origin {
        Origin::Unit(unit) => clean(unit),
        Origin::External => "external".into(),
        Origin::Unknown => "unknown".into(),
    };
    let stale = if task.stale { " (stale)" } else { "" };
    writeln!(out, "  pool       {}", clean(&task.pool))?;
    writeln!(out, "  kind       {kind}")?;
    writeln!(out, "  state      {}{stale}", task.state.name())?;
    writeln!(out, "  origin     {origin}")?;
    writeln!(out, "  actor      unknown")?;
    writeln!(
        out,
        "  started    {}",
        task.started_at.map_or("unknown".into(), at)
    )?;
    if let Some(ended) = task.ended_at {
        writeln!(out, "  ended      {}", at(ended))?;
    }
    if let Some(errors) = task.errors {
        writeln!(out, "  errors     {errors}")?;
    }
    let (progress, rate, remaining) = progress(task);
    writeln!(out, "  progress   {progress}")?;
    writeln!(out, "  rate       {rate}")?;
    writeln!(out, "  remaining  {remaining}")
}

/// Exact bytes beside binary units; rate and ETA stay unknown until measured.
fn progress(task: &Task) -> (String, String, String) {
    let progress = match task.total_bytes {
        0 => "unknown".into(),
        total => format!(
            "{:.1} % ({} of {}; {} of {} bytes)",
            task.done_bytes.min(total) as f64 * 100.0 / total as f64,
            iec(task.done_bytes),
            iec(total),
            task.done_bytes,
            total
        ),
    };
    let rate = task
        .rate_bytes_per_second
        .map_or("unknown".into(), |r| format!("{}/s", iec(r)));
    let remaining = task.eta_seconds.map_or("unknown".into(), duration);
    let stale = if task.stale { " (stale)" } else { "" };
    (format!("{progress}{stale}"), rate, remaining)
}

fn bytes(value: u64) -> String {
    format!("{} ({value} bytes)", iec(value))
}

fn fail_pools(err: &mut impl Write, errors: &BTreeMap<String, ReadError>) -> io::Result<()> {
    for (pool, error) in errors {
        let what = format!("cannot read task status of {}", clean(pool));
        fail(err, &what, *error)?;
    }
    Ok(())
}

fn fail(err: &mut impl Write, what: &str, error: ReadError) -> io::Result<()> {
    writeln!(err, "zino: {what}: {}. {}", describe(error), explain(error))
}

/// A change `zino plan` previews. Built only from validated arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    Maintenance(Op, String),
    Snapshot {
        dataset: String,
        name: String,
        recursive: bool,
    },
    Set {
        dataset: String,
        setting: Setting,
        value: String,
    },
    Inherit {
        dataset: String,
        setting: Setting,
    },
}

impl Plan {
    /// Parse the arguments after `plan`. Values are checked later, like the browser's.
    pub fn parse(args: &[&str]) -> Result<Self, &'static str> {
        let dataset = |name: &str| {
            valid_name(name)
                .then(|| name.to_owned())
                .ok_or("Expected a filesystem or volume name.")
        };
        let setting = |name: &str| Setting::parse(name).ok_or("Unknown property.");
        match args {
            [kind @ ("scrub" | "trim"), action, pool] => {
                let op = match (*kind, *action) {
                    ("scrub", "start") => Op::ScrubStart,
                    ("scrub", "errors") => Op::ScrubErrors,
                    ("scrub", "pause") => Op::ScrubPause,
                    ("scrub", "stop") => Op::ScrubStop,
                    ("trim", "start") => Op::TrimStart,
                    ("trim", "suspend") => Op::TrimSuspend,
                    ("trim", "cancel") => Op::TrimCancel,
                    _ => return Err("Unknown scrub or TRIM action."),
                };
                if !valid_pool_name(pool) {
                    return Err("Expected a pool name.");
                }
                Ok(Self::Maintenance(op, (*pool).to_owned()))
            }
            ["snapshot", target, rest @ ..] => {
                let recursive = match rest {
                    [] => false,
                    ["--recursive"] => true,
                    _ => return Err("snapshot takes only --recursive."),
                };
                let (name, snapshot) = target
                    .split_once('@')
                    .filter(|(_, s)| !s.is_empty())
                    .ok_or("Expected DATASET@NAME.")?;
                Ok(Self::Snapshot {
                    dataset: dataset(name)?,
                    name: snapshot.to_owned(),
                    recursive,
                })
            }
            ["set", name, assignment] => {
                let (property, value) = assignment
                    .split_once('=')
                    .ok_or("Expected PROPERTY=VALUE.")?;
                Ok(Self::Set {
                    dataset: dataset(name)?,
                    setting: setting(property)?,
                    value: value.to_owned(),
                })
            }
            ["inherit", name, property] => Ok(Self::Inherit {
                dataset: dataset(name)?,
                setting: setting(property)?,
            }),
            _ => Err("Expected scrub, trim, snapshot, set or inherit with their arguments."),
        }
    }
}

/// Preview a change from fresh readings as the caller. Never contacts the helper.
pub async fn plan(
    runner: &impl Runner,
    plan: &Plan,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<u8> {
    let (previewed, grant) = match plan {
        Plan::Maintenance(op, pool) => (
            preview::maintenance(runner, *op, pool)
                .await
                .map(|(p, _)| p),
            helper_command(Change::Maintenance, pool),
        ),
        Plan::Snapshot {
            dataset,
            name,
            recursive,
        } => (
            match preview::snapshot(runner, dataset, *recursive, name).await {
                Ok(snapshot) => preview::change(runner, &Work::Snapshot(snapshot)).await,
                Err(refusal) => Err(refusal),
            },
            helper_command(Change::Dataset, dataset),
        ),
        Plan::Set {
            dataset, setting, ..
        }
        | Plan::Inherit { dataset, setting } => {
            let action = match plan {
                Plan::Set { value, .. } => preview::Action::Set(value.clone()),
                _ => preview::Action::Inherit,
            };
            (
                match preview::properties(runner, dataset, vec![(*setting, action)]).await {
                    Ok(change) => preview::change(runner, &Work::Property(change, None)).await,
                    Err(refusal) => Err(refusal),
                },
                helper_command(Change::Dataset, dataset),
            )
        }
    };
    match previewed {
        Ok(preview) => {
            write_preview(out, &preview, &grant)?;
            Ok(OK)
        }
        Err(refusal) => {
            writeln!(out, "{}", clean(&refusal.heading))?;
            write_lines(out, "Observed state", &refusal.state)?;
            writeln!(err, "zino: {}", clean(&refusal.problem))?;
            Ok(match refusal.kind {
                Refused::ReadFailed => FAILED,
                _ => REFUSED,
            })
        }
    }
}

fn write_lines(out: &mut impl Write, title: &str, lines: &[String]) -> io::Result<()> {
    if !lines.is_empty() {
        writeln!(out, "\n{title}")?;
    }
    for line in lines {
        writeln!(out, "  {}", clean(line))?;
    }
    Ok(())
}

fn write_preview(out: &mut impl Write, preview: &Preview, grant: &str) -> io::Result<()> {
    writeln!(out, "{}", clean(&preview.heading))?;
    write_lines(out, preview.state_title, &preview.state)?;
    writeln!(out, "\n{}", clean(&preview.message))?;
    if let Some(warning) = preview.warning {
        writeln!(out, "\nWarning: {warning}")?;
    }
    if let Some(command) = &preview.command {
        writeln!(out, "\nNative command\n  {}", clean(command))?;
    }
    writeln!(
        out,
        "\nApply it in the browser while `{}` or a wider grant runs. zino plan never applies.",
        clean(grant)
    )
}

/// Host text can carry escape sequences; show them instead of executing them.
pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| {
            if misleading(c) {
                format!("\\u{{{:x}}}", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}
