//! The task panel, which lists native work and changes applied through Zino.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::{Control, page, unreadable};
use zino_core::format::{duration, iec, rfc3339};
use zino_core::maintenance::Op;
use zino_core::task::{self, Kind, Operation, Origin, Task};
use zino_core::zpool::ReadError;

/// The task panel below every page, rendered from the shared snapshot.
pub(crate) struct Panel {
    pub(super) rows: Vec<TaskRow>,
    pub(super) note: Option<String>,
    pub(super) writes: bool,
    /// What the folded panel still says.
    pub(super) summary: String,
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
    pub(super) started: String,
    pub(super) origin: String,
    pub(super) actor: String,
    pub(super) target: String,
    pub(super) kind: String,
    pub(super) progress: String,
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
    at.map_or(UNKNOWN.into(), |secs| {
        rfc3339(UNIX_EPOCH + Duration::from_secs(secs))
    })
}

impl TaskRow {
    fn new(task: &Task, writes: bool) -> Self {
        let progress = match task.total_bytes {
            0 => UNKNOWN.into(),
            total => format!(
                "{:.1} % ({} of {})",
                task.done_bytes.min(total) as f64 * 100.0 / total as f64,
                iec(task.done_bytes),
                iec(total)
            ),
        };
        Self {
            id: task.id.clone(),
            started: started(task.started_at),
            origin: match &task.origin {
                Origin::Unit(unit) => unit.clone(),
                Origin::External => "External".into(),
                Origin::Unknown => UNKNOWN.into(),
            },
            actor: UNKNOWN.into(),
            target: task.pool.clone(),
            kind: kind_name(task.kind).into(),
            progress,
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
}

impl From<&Operation> for TaskRow {
    fn from(operation: &Operation) -> Self {
        Self {
            id: operation.id.clone(),
            started: started(operation.started_at),
            origin: "Zino".into(),
            actor: operation.account.clone(),
            target: operation.target.clone(),
            kind: operation.label.clone(),
            progress: operation.note.clone(),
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

/// Cancelled work stands out; the others need no color.
fn task_class(task: &Task) -> &'static str {
    match task.state {
        zino_core::task::State::Cancelled => "warn",
        _ => "",
    }
}

/// How many tasks run and what the newest two are.
pub(super) fn summary(tasks: &[&Task], operations: &[Operation]) -> String {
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
        return "Nothing running".into();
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
    format!("{count}{}{more}", named.join(", "))
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Scrub => "Scrub",
        Kind::Resilver => "Resilver",
        Kind::Trim => "TRIM",
        Kind::Expansion => "RAIDZ expansion",
    }
}

impl Panel {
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
            let row = TaskRow::new(t, writes && error.is_none());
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
            summary: summary(&native, operations),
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
