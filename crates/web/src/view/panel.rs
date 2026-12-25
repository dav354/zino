//! The task panel, which lists native work and changes applied through Zino.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::time::SystemTime;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::{Control, Moment, page, unreadable};
use zino_core::format::{ago, duration, iec, plural, unix};
use zino_core::maintenance::Op;
use zino_core::task::{self, Kind, Operation, Origin, State, Task};
use zino_core::zpool::ReadError;

/// The task panel below every page, rendered from the shared snapshot.
pub(crate) struct Panel {
    pub(super) rows: Vec<TaskRow>,
    pub(super) note: Option<String>,
    pub(super) writes: bool,
    /// What the folded panel still says.
    pub(super) summary: String,
    /// The pools whose work is unknown now; `None` for all of them.
    unread: Option<Vec<String>>,
}

/// The parts of the panel that change, for a page that is already open.
#[derive(Template)]
#[template(path = "tasks.html")]
struct Tasks {
    panel: Panel,
}

pub(crate) fn tasks(panel: Panel) -> Response {
    page(StatusCode::OK, &Tasks { panel })
}

pub(super) struct TaskRow {
    pub(super) id: String,
    /// Markup, as a known time is an element.
    pub(super) started: String,
    pub(super) origin: String,
    /// Who did it, where Zino knows; empty otherwise.
    pub(super) actor: String,
    pub(super) target: String,
    pub(super) kind: String,
    pub(super) progress: String,
    /// When finished work ended.
    pub(super) ended: Option<Moment>,
    ended_at: Option<u64>,
    /// How long finished work took; empty for all other.
    took: String,
    /// How many errors it found, as far as that is known.
    found: String,
    /// The share done, and whether errors were found by now.
    percent: String,
    pub(super) errors: bool,
    /// The pool of native work; empty for a change.
    guid: String,
    pub(super) rate: String,
    pub(super) remaining: String,
    pub(super) state: &'static str,
    pub(super) class: &'static str,
    pub(super) active: bool,
    pub(super) stale: bool,
    pub(super) controls: Vec<Control>,
}

pub(super) const UNKNOWN: &str = "unknown";

fn started(at: Option<u64>) -> String {
    at.map_or(UNKNOWN.into(), |at| Moment::from(at).to_string())
}

/// The parts that are known, e.g. `5 h 33 min, no errors`.
fn joined<const N: usize>(parts: [&str; N]) -> String {
    let known: Vec<_> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    known.join(", ")
}

impl TaskRow {
    fn new(task: &Task, operations: &[Operation], writes: bool) -> Self {
        // Native state names nobody; only a change of this server can (ADR 0016).
        let own = match task.origin {
            Origin::Unit(_) => None,
            Origin::External | Origin::Unknown => operations.iter().find(|o| o.started(task)),
        };
        let percent = match task.total_bytes {
            0 => String::new(),
            total => format!(
                "{:.1} %",
                task.done_bytes.min(total) as f64 * 100.0 / total as f64
            ),
        };
        let done = match task.total_bytes {
            0 => UNKNOWN.into(),
            total => format!("{percent} ({} of {})", iec(task.done_bytes), iec(total)),
        };
        let took = task.ended_at.zip(task.started_at);
        let took = took.map_or(String::new(), |(end, start)| {
            duration(end.saturating_sub(start))
        });
        let errors = match task.errors {
            Some(0) if task.state.is_active() => String::new(),
            Some(0) => "no errors".into(),
            Some(count) => plural(count, "error"),
            None => String::new(),
        };
        let progress = match task.state {
            State::Completed => joined([&took, &errors]),
            _ => joined([&done, &took, &errors]),
        };
        Self {
            id: task.id.clone(),
            started: started(task.started_at),
            origin: match (&task.origin, own) {
                (Origin::Unit(unit), _) => unit.clone(),
                (_, Some(_)) => "Zino".into(),
                (Origin::External, None) => "External".into(),
                (Origin::Unknown, None) => UNKNOWN.into(),
            },
            actor: own.map(|o| o.account.clone()).unwrap_or_default(),
            target: task.pool.clone(),
            kind: kind_name(task.kind).into(),
            progress,
            ended: task.ended_at.map(Moment::from),
            ended_at: task.ended_at,
            took,
            found: errors,
            percent,
            errors: task.errors.is_some_and(|count| count > 0),
            guid: task.pool_guid.to_string(),
            rate: task
                .rate_bytes_per_second
                .map_or(UNKNOWN.into(), |r| format!("{}/s", iec(r))),
            remaining: task.eta_seconds.map_or(UNKNOWN.into(), duration),
            state: task.state.name(),
            class: task_class(task),
            active: task.state.is_active(),
            stale: task.stale,
            controls: if writes
                && !task.stale
                && task.state.is_active()
                && zino_core::maintenance::valid_pool_name(&task.pool)
            {
                let observed = zino_core::maintenance::summarize(
                    task.pool_guid,
                    std::slice::from_ref(task),
                    false,
                );
                let ops = match task.kind {
                    Kind::Scrub => &[Op::ScrubStart, Op::ScrubPause, Op::ScrubStop][..],
                    Kind::Trim => &[Op::TrimStart, Op::TrimSuspend, Op::TrimCancel],
                    Kind::Resilver | Kind::Expansion => &[],
                };
                ops.iter()
                    .filter(|op| op.allowed(&observed))
                    .map(|&op| Control::new(&task.pool, op, &observed))
                    .collect()
            } else {
                Vec::new()
            },
        }
    }

    /// What became of the work, e.g. `7 days ago, no errors` or `running, 64.0 %, 2 h 3 min left`.
    /// `detailed` adds how long finished work took.
    pub(super) fn outcome(&self, now: SystemTime, detailed: bool) -> String {
        let ended = self
            .ended_at
            .map(|at| ago(unix(now), at))
            .unwrap_or_default();
        let took = if detailed { self.took.as_str() } else { "" };
        match self.state {
            "completed" => joined([&ended, took, &self.found]),
            "cancelled" => joined([format!("cancelled {ended}").trim_end(), took, &self.found]),
            state => joined([state, &self.percent, &self.left(), &self.found]),
        }
    }

    fn left(&self) -> String {
        match self.remaining.as_str() {
            "" | UNKNOWN => String::new(),
            time => format!("{time} left"),
        }
    }
}

/// A label without its target, which has a column of its own.
fn brief(label: &str, target: &str) -> String {
    // A restore names files, which can look like anything.
    if label.starts_with("Restore ") {
        return label.into();
    }
    match label.strip_suffix(&format!(" {target}")) {
        Some(verb) => verb.trim_end_matches(" on").trim_end_matches(" of").into(),
        None => label.replacen(&format!(" {target}@"), " @", 1),
    }
}

impl From<&Operation> for TaskRow {
    fn from(operation: &Operation) -> Self {
        Self {
            id: operation.id.clone(),
            started: started(operation.started_at),
            origin: "Zino".into(),
            actor: operation.account.clone(),
            target: operation.target.clone(),
            kind: brief(&operation.label, &operation.target),
            progress: operation.note.clone(),
            ended: None,
            ended_at: None,
            took: String::new(),
            found: String::new(),
            percent: String::new(),
            errors: false,
            guid: String::new(),
            rate: String::new(),
            remaining: String::new(),
            state: operation.outcome.name(),
            class: match operation.outcome {
                task::Outcome::Failed => "bad",
                task::Outcome::Unknown | task::Outcome::Cancelled => "warn",
                task::Outcome::Running | task::Outcome::Completed => "",
            },
            // Commands report no progress to follow.
            active: false,
            stale: false,
            controls: Vec::new(),
        }
    }
}

/// Errors and cancelled work stand out; the others need no color.
fn task_class(task: &Task) -> &'static str {
    match (task.errors, task.state) {
        (Some(1..), _) => "bad",
        (_, State::Cancelled) => "warn",
        _ => "",
    }
}

/// How many tasks run and what the newest two are.
fn summary(tasks: &[&Task], operations: &[Operation]) -> Option<String> {
    let changes = operations
        .iter()
        .rev()
        .filter(|o| o.outcome == task::Outcome::Running)
        .map(|o| o.label.clone());
    let work = tasks.iter().filter(|t| t.state.is_active()).map(|t| {
        let done = match t.total_bytes {
            0 => String::new(),
            total => format!(
                " {:.0} %",
                t.done_bytes.min(total) as f64 * 100.0 / total as f64
            ),
        };
        format!("{} {}{done}", kind_name(t.kind), t.pool)
    });
    let active: Vec<_> = changes.chain(work).collect();
    if active.is_empty() {
        return None;
    }
    let count = if active.len() > 1 {
        format!("{} running: ", active.len())
    } else {
        String::new()
    };
    let more = if active.len() > 2 {
        format!(" and {} more", active.len() - 2)
    } else {
        String::new()
    };
    let named = &active[..active.len().min(2)];
    Some(format!("{count}{}{more}", named.join(", ")))
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Scrub => "Scrub",
        Kind::Resilver => "Resilver",
        Kind::Trim => "TRIM",
        Kind::Expansion => "RAIDZ expansion",
    }
}

/// The kinds that read all data, of which a pool remembers the last one.
pub(super) const SCANS: &[&str] = &["Scrub", "Resilver"];

impl Panel {
    /// The latest work of one of these kinds on a pool, or the word for having none to show.
    pub(super) fn latest(
        &self,
        (pool, guid): (&str, &str),
        kinds: &[&str],
    ) -> Result<&TaskRow, &'static str> {
        let mut rows = self.rows.iter();
        let found = rows.find(|row| row.guid == guid && kinds.contains(&row.kind.as_str()));
        found.ok_or(match &self.unread {
            Some(pools) if pools.iter().all(|name| name != pool) => "none on record",
            _ => UNKNOWN,
        })
    }

    pub(crate) fn new(
        tasks: &[Task],
        operations: &[Operation],
        error: Option<ReadError>,
        pool_errors: &BTreeMap<String, ReadError>,
        writes: bool,
    ) -> Self {
        let mut native: Vec<_> = tasks.iter().collect();
        native.sort_by_key(|t| Reverse(t.started_at));
        let work = native.iter().map(|t| {
            let row = TaskRow::new(t, operations, writes && error.is_none());
            (t.state.is_active(), t.started_at, row)
        });
        let changes = operations.iter().rev().map(|o| {
            let running = o.outcome == task::Outcome::Running;
            (running, o.started_at, TaskRow::from(o))
        });
        let mut rows: Vec<_> = changes.chain(work).collect();
        // Active work first, then the most recent.
        rows.sort_by_key(|(active, started, _)| (!active, Reverse(*started)));
        Self {
            writes,
            summary: match summary(&native, operations) {
                Some(running) => running,
                None if error.is_some() || !pool_errors.is_empty() => "Status unknown".into(),
                None => "Nothing running".into(),
            },
            unread: match error {
                Some(_) => None,
                None => Some(pool_errors.keys().cloned().collect()),
            },
            rows: rows.into_iter().map(|(.., row)| row).collect(),
            note: match error {
                // The dashboard already explains this.
                Some(ReadError::Unavailable) => Some("No tasks without OpenZFS.".into()),
                Some(e) => Some(unreadable("task status", e)),
                None if pool_errors.is_empty() => None,
                None => Some(
                    pool_errors
                        .iter()
                        .map(|(pool, e)| unreadable(&format!("task status of {pool}"), *e))
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_work_says_how_long_it_takes_if_that_is_known() {
        let operation = Operation {
            id: "1".into(),
            label: "Scrub tank".into(),
            target: "tank".into(),
            account: "alice".into(),
            starts: None,
            outcome: task::Outcome::Running,
            note: String::new(),
            started_at: None,
            ended_at: None,
        };
        for (remaining, text) in [
            ("2 h 3 min", "running, 2 h 3 min left"),
            (UNKNOWN, "running"),
            ("", "running"),
        ] {
            let mut row = TaskRow::from(&operation);
            row.remaining = remaining.into();
            assert_eq!(row.outcome(SystemTime::now(), false), text);
        }
    }

    #[test]
    fn a_task_does_not_repeat_its_target() {
        for (label, short) in [
            ("Set atime=on on tank/a", "Set atime=on"),
            ("Rewrite the files of tank/a", "Rewrite the files"),
            ("Destroy tank/a", "Destroy"),
            (
                "Snapshot tank/a@x and descendants",
                "Snapshot @x and descendants",
            ),
            ("Clone tank/a@x to tank/a2", "Clone @x to tank/a2"),
            // Other names that only look like it stay whole.
            (
                "Create filesystem tank/a/tank/a",
                "Create filesystem tank/a/tank/a",
            ),
            (
                "Restore my tank/a@x as tank/a",
                "Restore my tank/a@x as tank/a",
            ),
        ] {
            assert_eq!(brief(label, "tank/a"), short);
        }
    }
}
