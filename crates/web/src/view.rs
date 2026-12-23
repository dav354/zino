//! Server-rendered pages. The URL holds the selection.

use std::collections::BTreeMap;

use askama::Template;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};

use crate::messages::{describe, explain};
use icon::Icon;
use zino_core::PoolSummary;
use zino_core::change::in_subtree;
use zino_core::dataset::Dataset;
use zino_core::dataset::DatasetKind;
use zino_core::discovery::{Discovery, Kept, Topology, Vdev};
use zino_core::format::{duration, iec, rfc3339};
use zino_core::maintenance::{OPS, Observed, Op, describe as describe_observed};
use zino_core::task::{self, Entry, Kind, Operation, Origin, Task};
use zino_core::zpool::ReadError;

pub(crate) mod create;
pub(crate) mod dataset;
pub(crate) mod disk;
pub(crate) mod field;
mod icon;
pub(crate) mod pool;
pub(crate) mod property;
pub(crate) mod settings;
pub(crate) mod snapshot;

/// Which part of a page a request asked for. Never what it is allowed to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// The full document; the only shape without scripts.
    Page,
    /// Tree and main part, below the header and above the task panel.
    Workspace,
    /// The main part alone, inside the open dialog.
    Dialog,
}

/// Who is looking at which host, and which part of the page they need.
#[derive(Clone, Copy)]
pub(crate) struct Site<'a> {
    pub(crate) host: &'a str,
    pub(crate) user: &'a str,
    pub(crate) shape: Shape,
}

pub(crate) fn page(status: StatusCode, template: &impl Template) -> Response {
    match template.render() {
        Ok(html) => (status, Html(html)).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Shown instead of a result when the session ended: a page, or the content of the dialog.
#[derive(Template)]
#[template(path = "expired.html")]
struct Expired {
    full: bool,
}

/// The request had no valid session, so nothing was planned or applied.
pub(crate) fn expired(shape: Shape) -> Response {
    let full = shape != Shape::Dialog;
    let mut response = page(StatusCode::UNAUTHORIZED, &Expired { full });
    if shape == Shape::Workspace {
        // HTMX then leaves the page instead of swapping this answer in.
        let login = HeaderValue::from_static("/login");
        response.headers_mut().insert("hx-redirect", login);
    }
    response
}

/// Header, breadcrumb and refresh line.
pub(crate) struct Frame<'a> {
    site: Site<'a>,
    crumbs: Vec<Crumb>,
    observed: String,
    path: String,
    title: String,
    panel: Panel,
}

struct Crumb {
    label: String,
    href: String,
}

/// The task panel below every page, rendered from the shared snapshot.
pub(crate) struct Panel {
    rows: Vec<TaskRow>,
    note: Option<String>,
    writes: bool,
    /// What the folded panel still says.
    summary: String,
}

struct TaskRow {
    id: String,
    started: String,
    origin: String,
    actor: String,
    target: String,
    kind: String,
    progress: String,
    rate: String,
    remaining: String,
    state: &'static str,
    class: &'static str,
    active: bool,
    stale: bool,
    controls: Vec<Control>,
}

const UNKNOWN: &str = "unknown";

impl TaskRow {
    fn new(task: &Task, writes: bool) -> Self {
        let at = |secs: u64| rfc3339(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs));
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
            started: task.started_at.map_or(UNKNOWN.into(), at),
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
        let started = operation.started_at.unwrap_or_default();
        Self {
            id: operation.id.clone(),
            started: rfc3339(std::time::UNIX_EPOCH + std::time::Duration::from_secs(started)),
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

/// How many tasks run and what the newest two are. `tasks.js` repeats this for updates.
fn summary(tasks: &[&Task], operations: &[Operation]) -> String {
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
        native.sort_by_key(|t| std::cmp::Reverse(t.started_at));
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
        rows.sort_by_key(|(active, started, _)| (!active, std::cmp::Reverse(*started)));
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

fn unreadable(what: &str, error: ReadError) -> String {
    format!(
        "Could not read {what}: {}. {}",
        describe(error),
        explain(error)
    )
}

/// Current data, or the retained copy alongside the error that replaced it.
struct Reading<'d, T> {
    data: Option<&'d T>,
    error: Option<ReadError>,
    since: Option<String>,
}

fn reading<'d, T>(current: &'d Result<T, ReadError>, kept: &'d Option<Kept<T>>) -> Reading<'d, T> {
    match current {
        Ok(data) => Reading {
            data: Some(data),
            error: None,
            since: None,
        },
        Err(error) => Reading {
            data: kept.as_ref().map(|k| &k.data),
            error: Some(*error),
            since: kept.as_ref().map(|k| rfc3339(k.observed_at)),
        },
    }
}

impl<T> Reading<'_, T> {
    /// A sentence for a failed section, or `None` when it is current.
    fn note(&self, what: &str) -> Option<String> {
        let error = self.error?;
        let tail = match &self.since {
            Some(since) => format!("Showing the last successful reading from {since}."),
            None => "No inventory is shown.".into(),
        };
        Some(format!("{} {tail}", unreadable(what, error)))
    }

    fn check(&self, label: &'static str, ok: String) -> Check {
        let (state, text) = match (self.error, &self.since) {
            (None, _) => ("ok", ok),
            (Some(e), Some(since)) => ("stale", format!("{} Last read {since}.", explain(e))),
            (Some(e), None) => ("error", explain(e).into()),
        };
        Check { label, state, text }
    }
}

/// Percent-encode a dataset name for a path, keeping `/` as a separator.
pub(crate) fn href(prefix: &str, name: &str) -> String {
    let mut out = String::from(prefix);
    for byte in name.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b':' | b'/' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn aria(current: bool) -> &'static str {
    if current { "page" } else { "false" }
}

/// A tree entry that renders its descendants inside itself.
#[derive(Template)]
#[template(path = "branch.html")]
struct Branch {
    name: String,
    label: String,
    href: String,
    icon: Icon,
    /// `aria-current` value: "page" or "false".
    current: &'static str,
    /// Whether scripts may swap the target in place instead of loading a page.
    swap: bool,
    /// Health of a pool or a missing key, in words.
    state: Option<State>,
    /// Space charged to the dataset, shown while there is nothing to report.
    size: Option<String>,
    children: Vec<Branch>,
}

struct State {
    text: String,
    class: &'static str,
}

/// The class that colors a pool or device state; the text always accompanies it.
fn health(state: &str) -> &'static str {
    match state {
        // A spare is ready or replaces a failed device.
        "ONLINE" | "AVAIL" | "INUSE" => "ok",
        "DEGRADED" => "warn",
        "OFFLINE" | "REMOVED" => "off",
        _ => "bad",
    }
}

/// Pools, then their child datasets in component order (not byte order).
/// `swap` allows in-place navigation, which only dataset pages support so far.
fn nav(found: &Discovery, selected: Option<&str>, swap: bool) -> Vec<Branch> {
    let pools = reading(&found.pools, &found.stale.pools);
    let datasets = reading(&found.datasets, &found.stale.datasets);
    let properties = reading(&found.properties, &found.stale.properties);
    let topology = reading(&found.status, &found.stale.status).data;
    let mut names: Vec<&str> = match pools.data {
        Some(pools) => pools.iter().map(|p| p.name.as_str()).collect(),
        None => datasets
            .data
            .into_iter()
            .flat_map(|d| d.keys())
            .filter(|n| !n.contains('/'))
            .map(String::as_str)
            .collect(),
    };
    names.dedup();
    let mut children: Vec<_> = datasets
        .data
        .into_iter()
        .flatten()
        .filter(|(name, _)| name.contains('/'))
        .collect();
    children.sort_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
    names
        .into_iter()
        .map(|pool| {
            let unreadable = topology.is_some_and(|t| t.errors.contains_key(pool));
            let health = pools
                .data
                .and_then(|p| p.iter().find(|p| p.name == pool))
                .filter(|p| p.health != "ONLINE")
                .map(|p| State {
                    text: p.health.to_lowercase(),
                    class: health(&p.health),
                })
                .or(unreadable.then(|| State {
                    text: "unreadable".into(),
                    class: "warn",
                }));
            // Ancestors of the next entry, outermost first.
            let mut open = vec![Branch {
                name: pool.into(),
                label: pool.into(),
                href: href("/pools/", pool),
                icon: icon::POOL,
                current: aria(selected == Some(pool)),
                swap: false,
                state: health,
                size: datasets
                    .data
                    .and_then(|d| d.get(pool))
                    .map(|d| iec(d.used_bytes)),
                children: Vec::new(),
            }];
            for (name, dataset) in children.iter().filter(|(n, _)| in_subtree(n, pool)) {
                while open.len() > 1 && open.last().is_some_and(|b| !in_subtree(name, &b.name)) {
                    close(&mut open);
                }
                let locked = properties
                    .data
                    .and_then(|p| p.get(*name))
                    .filter(|p| p.guid == dataset.guid)
                    .and_then(|p| p.key_status.as_ref())
                    .is_some_and(|status| status.value == "unavailable");
                open.push(Branch {
                    name: (*name).clone(),
                    label: name.rsplit('/').next().unwrap_or(name).into(),
                    href: href("/datasets/", name),
                    icon: match dataset.kind {
                        DatasetKind::Filesystem { .. } => icon::FILESYSTEM,
                        DatasetKind::Volume { .. } => icon::VOLUME,
                    },
                    current: aria(selected == Some(name.as_str())),
                    swap,
                    state: locked.then(|| State {
                        text: "locked".into(),
                        class: "off",
                    }),
                    size: Some(iec(dataset.used_bytes)),
                    children: Vec::new(),
                });
            }
            while open.len() > 1 {
                close(&mut open);
            }
            open.remove(0)
        })
        .collect()
}

/// Move the innermost open branch into its parent.
fn close(open: &mut Vec<Branch>) {
    if let Some(done) = open.pop()
        && let Some(parent) = open.last_mut()
    {
        parent.children.push(done);
    }
}

impl<'a> Frame<'a> {
    pub(crate) fn new(
        found: &Discovery,
        site: Site<'a>,
        path: String,
        title: String,
        panel: Panel,
    ) -> Self {
        Self {
            site,
            crumbs: Vec::new(),
            observed: rfc3339(found.observed_at),
            path,
            title,
            panel,
        }
    }

    fn at_dashboard(&self) -> &'static str {
        aria(self.path == "/")
    }

    fn at_settings(&self) -> &'static str {
        aria(self.path == "/settings")
    }

    fn dashboard_icon(&self) -> Icon {
        icon::DASHBOARD
    }

    fn settings_icon(&self) -> Icon {
        icon::SLIDERS
    }

    fn page(&self) -> bool {
        self.site.shape == Shape::Page
    }

    fn dialog(&self) -> bool {
        self.site.shape == Shape::Dialog
    }
}

struct Check {
    label: &'static str,
    state: &'static str,
    text: String,
}

/// `part` of `total` in units of `scale`, never more than the whole.
fn share(part: u64, total: u64, scale: u64) -> u64 {
    let units = u128::from(part) * u128::from(scale) / u128::from(total.max(1));
    u64::try_from(units).unwrap_or(scale).min(scale)
}

/// From here on ZFS has less room to place data well.
const NEARLY_FULL: u64 = 80;

/// Something the operator should look at, with the page that shows it.
struct Problem {
    title: String,
    text: String,
    href: String,
}

/// Why an existing checkpoint matters.
fn checkpoint_text(checkpoint: &task::Checkpoint) -> String {
    let since = checkpoint.since.map_or(String::new(), |secs| {
        let at = rfc3339(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs));
        format!("Exists since {at}. ")
    });
    format!(
        "{since}Holds {} and blocks changes to the devices until it is discarded.",
        iec(checkpoint.bytes)
    )
}

/// What needs attention in each pool, in the order of the list.
fn problems(
    found: &Discovery,
    rows: &[Row],
    facts: &BTreeMap<String, task::Facts>,
) -> Vec<Problem> {
    let status = reading(&found.status, &found.stale.status).data;
    let mut problems = Vec::new();
    for row in rows {
        if row.health != "ONLINE" {
            let mut members = Vec::new();
            if let Some(root) = status.and_then(|s| s.pools.get(&row.name)) {
                failed_members(root, &mut members);
            }
            problems.push(Problem {
                title: format!("{} is {}", row.name, row.health),
                text: if members.is_empty() {
                    "Open the pool for details.".into()
                } else {
                    format!("{}.", members.join(", "))
                },
                href: row.href.clone(),
            });
        }
        let facts = facts.get(&row.name);
        if facts.is_some_and(|f| f.damaged) {
            problems.push(Problem {
                title: format!("{} has data errors", row.name),
                text: "Some files or metadata could not be read. zpool status -v lists them."
                    .into(),
                href: row.href.clone(),
            });
        }
        if let Some(checkpoint) = facts.and_then(|f| f.checkpoint.as_ref()) {
            problems.push(Problem {
                title: format!("{} has a checkpoint", row.name),
                text: checkpoint_text(checkpoint),
                href: row.href.clone(),
            });
        }
        if row.percent >= NEARLY_FULL {
            problems.push(Problem {
                title: format!("{} is {} % full", row.name, row.percent),
                text: format!("{} free. Writes get slower as the pool fills up.", row.free),
                href: row.href.clone(),
            });
        }
    }
    problems
}

/// Devices that explain an unhealthy pool, without the groups above them.
fn failed_members(vdev: &Vdev, members: &mut Vec<String>) {
    if vdev.vdevs.is_empty() && health(&vdev.state) != "ok" {
        members.push(format!("{} is {}", vdev.name, vdev.state));
    }
    for child in vdev.vdevs.values() {
        failed_members(child, members);
    }
}

/// A dataset without children, so that no space is listed twice.
struct Largest {
    name: String,
    href: String,
    used: String,
    bytes: u64,
    /// Width of the bar out of 1000, relative to the largest one.
    share: u64,
}

const LARGEST: usize = 7;

fn largest(datasets: Option<&BTreeMap<String, Dataset>>) -> Vec<Largest> {
    let Some(datasets) = datasets else {
        return Vec::new();
    };
    let mut leaves: Vec<_> = datasets
        .iter()
        .filter(|(name, _)| {
            let below = format!("{name}/");
            name.contains('/')
                && !datasets
                    .range(below.clone()..)
                    .next()
                    .is_some_and(|(next, _)| next.starts_with(&below))
        })
        .collect();
    leaves.sort_by_key(|(_, dataset)| std::cmp::Reverse(dataset.used_bytes));
    leaves.truncate(LARGEST);
    let most = leaves.first().map_or(0, |(_, d)| d.used_bytes);
    leaves
        .into_iter()
        .map(|(name, dataset)| Largest {
            name: name.clone(),
            href: href("/datasets/", name),
            used: iec(dataset.used_bytes),
            bytes: dataset.used_bytes,
            share: share(dataset.used_bytes, most, 1000),
        })
        .collect()
}

pub(crate) struct Row {
    name: String,
    href: String,
    guid: String,
    health: String,
    class: &'static str,
    size_bytes: u64,
    allocated_bytes: u64,
    free_bytes: u64,
    size: String,
    allocated: String,
    free: String,
    percent: u64,
    /// Width of the bar out of 1000.
    share: u64,
    /// The latest scrub or resilver the pool remembers.
    scan: String,
}

impl From<&PoolSummary> for Row {
    fn from(pool: &PoolSummary) -> Self {
        Self {
            name: pool.name.clone(),
            href: href("/pools/", &pool.name),
            guid: pool.guid.to_string(),
            health: pool.health.clone(),
            class: health(&pool.health),
            size: iec(pool.size_bytes),
            allocated: iec(pool.allocated_bytes),
            free: iec(pool.free_bytes),
            size_bytes: pool.size_bytes,
            allocated_bytes: pool.allocated_bytes,
            free_bytes: pool.free_bytes,
            percent: share(pool.allocated_bytes, pool.size_bytes, 100),
            share: share(pool.allocated_bytes, pool.size_bytes, 1000),
            scan: String::new(),
        }
    }
}

/// The listing alone never presents a pool with unreadable status as healthy.
fn row(pool: &PoolSummary, topology: Option<&Topology>) -> Row {
    let mut row = Row::from(pool);
    if topology.is_some_and(|t| t.errors.contains_key(&pool.name)) {
        if row.class == "ok" {
            row.class = "warn";
        }
        row.health.push_str(" (status unreadable)");
    }
    row
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct Dashboard<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    rows: Vec<Row>,
    note: Option<String>,
    stale: bool,
    checks: Vec<(String, Check)>,
    not_installed: bool,
    problems: Vec<Problem>,
    largest: Vec<Largest>,
}

/// Neither tool is there, so every reading fails for the same reason.
fn not_installed(found: &Discovery) -> bool {
    let missing = Some(ReadError::Unavailable);
    found.versions.userland.as_ref().err().copied() == missing
        && found.pools.as_ref().err().copied() == missing
}

/// Failed probes, with those that failed for the same reason in one line.
fn failures(checks: Vec<Check>) -> Vec<(String, Check)> {
    let mut failures: Vec<(String, Check)> = Vec::new();
    for check in checks {
        if check.state == "ok" || check.label == "Pool list" {
            continue;
        }
        match failures.iter_mut().find(|(_, c)| c.text == check.text) {
            Some((labels, _)) => {
                labels.push_str(", ");
                labels.push_str(check.label);
            }
            None => failures.push((check.label.into(), check)),
        }
    }
    failures
}

/// Every probe of the host with its result, in a fixed order.
fn checks(found: &Discovery) -> Vec<Check> {
    if not_installed(found) {
        return vec![Check {
            label: "OpenZFS",
            state: "error",
            text: "Not installed. The dashboard names the packages.".into(),
        }];
    }
    let stale = &found.stale;
    let userland = reading(&found.versions.userland, &stale.userland);
    let module = reading(&found.versions.module, &stale.module);
    let topology = reading(&found.status, &stale.status);
    let mut topology_check = topology.check("Pool topology", "Available".into());
    if let Ok(Topology { errors, .. }) = &found.status
        && !errors.is_empty()
    {
        topology_check.state = "error";
        topology_check.text = errors
            .iter()
            .map(|(pool, error)| format!("{pool}: {}", explain(*error)))
            .collect::<Vec<_>>()
            .join(" ");
    }
    let mut checks = vec![
        userland.check("OpenZFS tools", userland.data.cloned().unwrap_or_default()),
        module.check("Kernel module", module.data.cloned().unwrap_or_default()),
    ];
    if found.versions.mismatch() == Some(true) {
        checks.push(Check {
            label: "Version match",
            state: "warning",
            text: format!(
                "The tools ({}) and the loaded kernel module ({}) are different releases.",
                userland.data.map_or("unknown", |v| v),
                module.data.map_or("unknown", |v| v),
            ),
        });
    }
    let available = || "Available".to_string();
    checks.extend([
        reading(&found.pools, &stale.pools).check("Pool list", available()),
        topology_check,
        reading(&found.features, &stale.features).check("Pool features", available()),
        reading(&found.datasets, &stale.datasets).check("Datasets", available()),
        reading(&found.properties, &stale.properties).check("Dataset properties", available()),
    ]);
    checks
}

pub(crate) fn dashboard(
    found: &Discovery,
    frame: Frame<'_>,
    facts: &BTreeMap<String, task::Facts>,
) -> Response {
    let pools = reading(&found.pools, &found.stale.pools);
    let topology = reading(&found.status, &found.stale.status).data;
    let mut rows: Vec<_> = pools
        .data
        .into_iter()
        .flatten()
        .map(|p| row(p, topology))
        .collect();
    for row in &mut rows {
        let scan = frame
            .panel
            .rows
            .iter()
            .find(|t| t.target == row.name && matches!(t.kind.as_str(), "Scrub" | "Resilver"));
        row.scan = scan.map_or_else(
            || "none on record".into(),
            |t| {
                if t.active {
                    format!(
                        "{} {}, {}",
                        t.kind,
                        t.state,
                        t.progress.split(" (").next().unwrap_or(UNKNOWN)
                    )
                } else {
                    format!(
                        "{} {}, started {}",
                        t.kind,
                        t.state,
                        t.started.split('T').next().unwrap_or(UNKNOWN)
                    )
                }
            },
        );
    }
    let page_data = Dashboard {
        nav: nav(found, None, false),
        problems: problems(found, &rows, facts),
        largest: largest(reading(&found.datasets, &found.stale.datasets).data),
        rows,
        note: pools.note("pools"),
        stale: pools.since.is_some(),
        // The pool list has its own note above the table.
        checks: failures(checks(found)),
        not_installed: not_installed(found),
        frame,
    };
    page(StatusCode::OK, &page_data)
}

#[derive(Template)]
#[template(path = "notice.html")]
struct Notice<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    heading: String,
    message: String,
}

fn notice(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    heading: String,
    message: String,
) -> Response {
    let nav = nav(found, None, false);
    page(
        status,
        &Notice {
            frame,
            nav,
            heading,
            message,
        },
    )
}

/// A vanished target gets an explanation, never a substitute.
fn missing(found: &Discovery, frame: Frame<'_>, kind: &str, name: &str) -> Response {
    let message = format!(
        "{kind} {name} is not in the current reading. It may have been destroyed, renamed or exported outside Zino. No other {} was selected in its place.",
        kind.to_lowercase()
    );
    notice(
        found,
        frame,
        StatusCode::NOT_FOUND,
        format!("{kind} not found"),
        message,
    )
}

/// One maintenance button: a form posting `op` to `action`.
pub(crate) struct Control {
    pub(crate) action: String,
    pub(crate) op: &'static str,
    pub(crate) label: &'static str,
}

impl Control {
    pub(crate) fn new(pool: &str, op: Op, observed: &Observed) -> Self {
        Self {
            action: format!("{}/maintenance", href("/pools/", pool)),
            op: op.name(),
            label: op.label(observed),
        }
    }
}

/// What the pool page offers to run; absent in read-only mode.
pub(crate) struct Maintenance {
    pub(crate) controls: Vec<Control>,
    pub(crate) state: Vec<String>,
}

impl Maintenance {
    pub(crate) fn new(pool: &str, observed: &Observed) -> Self {
        Self {
            controls: OPS
                .into_iter()
                .filter(|op| op.allowed(observed))
                .map(|op| Control::new(pool, op, observed))
                .collect(),
            state: describe_observed(observed),
        }
    }
}

/// A preview, refusal or result of a maintenance operation or dataset change.
pub(crate) struct Outcome {
    pub(crate) heading: String,
    /// Shown as an alert: why nothing ran or what went wrong.
    pub(crate) problem: Option<String>,
    /// The stable code of `problem`, rendered as `data-reason`.
    pub(crate) reason: &'static str,
    pub(crate) message: Option<String>,
    pub(crate) warning: Option<&'static str>,
    pub(crate) pool: String,
    /// Set for a dataset change; links back to the dataset instead of the pool.
    pub(crate) dataset: Option<String>,
    /// Where Apply posts the plan.
    pub(crate) apply: &'static str,
    pub(crate) state_title: &'static str,
    pub(crate) state: Vec<String>,
    pub(crate) command: Option<String>,
    /// The plan to apply; only a preview has one.
    pub(crate) plan: Option<String>,
    /// The name the operator must type before an irreversible plan runs.
    pub(crate) confirm: Option<String>,
    pub(crate) passphrase: bool,
    pub(crate) repeat_passphrase: bool,
    /// Offer a fresh preview of this operation.
    pub(crate) retry: Option<Control>,
    /// Return to the form with the reviewed values.
    pub(crate) edit: Option<Edit>,
    /// A dataset this change created, linked from its result.
    pub(crate) created: Option<String>,
    /// How far a dataset change got; `None` for a plain reading.
    pub(crate) step: Option<Step>,
}

/// The steps of every reviewed change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Configure,
    Review,
    Result,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Self::Configure => "configure",
            Self::Review => "review",
            Self::Result => "result",
        }
    }

    /// Every step with its `aria-current` value.
    fn list(self) -> [(&'static str, &'static str); 3] {
        [
            ("Configure", Self::Configure),
            ("Review", Self::Review),
            ("Result", Self::Result),
        ]
        .map(|(label, step)| (label, if step == self { "step" } else { "false" }))
    }
}

/// The values a review was planned from, to open its form again.
pub(crate) struct Edit {
    pub(crate) action: &'static str,
    pub(crate) fields: Vec<(&'static str, String)>,
}

impl Outcome {
    /// A scrub or TRIM page for `pool`; an empty pool name links nowhere.
    pub(crate) fn pool(pool: &str, heading: impl Into<String>) -> Self {
        Self {
            heading: heading.into(),
            problem: None,
            reason: "",
            message: None,
            warning: None,
            pool: pool.into(),
            dataset: None,
            apply: "/maintenance/apply",
            state_title: "Observed state",
            state: Vec::new(),
            command: None,
            plan: None,
            confirm: None,
            passphrase: false,
            repeat_passphrase: false,
            retry: None,
            edit: None,
            created: None,
            step: None,
        }
    }

    /// Show `problem` about an operation of `kind` on `target`.
    pub(crate) fn notice(
        &mut self,
        problem: &crate::workflow::Problem,
        kind: crate::messages::Kind,
        target: &str,
    ) {
        self.problem = Some(crate::messages::problem(problem, kind, target));
        self.reason = crate::messages::problem_code(problem);
    }

    /// A dataset change page that links back to `dataset`.
    pub(crate) fn dataset(dataset: &str, heading: impl Into<String>) -> Self {
        Self {
            dataset: Some(dataset.into()),
            apply: "/changes/apply",
            state_title: "Effect",
            step: Some(Step::Review),
            ..Self::pool(dataset.split('/').next().unwrap_or(dataset), heading)
        }
    }
}

#[derive(Template)]
#[template(path = "maintenance.html")]
struct OutcomePage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    pool_href: String,
    back_href: String,
    created_href: Option<String>,
    step: Option<Step>,
    outcome: Outcome,
}

pub(crate) fn outcome(
    found: &Discovery,
    mut frame: Frame<'_>,
    status: StatusCode,
    outcome: Outcome,
) -> Response {
    let (selected, back_href) = match &outcome.dataset {
        Some(dataset) => (dataset.as_str(), href("/datasets/", dataset)),
        None => (outcome.pool.as_str(), href("/pools/", &outcome.pool)),
    };
    frame.path = if selected.is_empty() {
        "/".into()
    } else {
        back_href.clone()
    };
    let page_data = OutcomePage {
        nav: nav(found, Some(selected), false),
        pool_href: href("/pools/", &outcome.pool),
        back_href,
        created_href: outcome.created.as_deref().map(|n| href("/datasets/", n)),
        step: outcome.step,
        outcome,
        frame,
    };
    page(status, &page_data)
}

struct HistoryRow {
    time: String,
    source: &'static str,
    subject: String,
    message: String,
}

#[derive(Template)]
#[template(path = "history.html")]
struct HistoryPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    rows: Vec<HistoryRow>,
    note: Option<String>,
}

/// Journal lines, newest first. Denied access is explained, not hidden.
pub(crate) fn history(
    found: &Discovery,
    frame: Frame<'_>,
    entries: &Result<Vec<Entry>, ReadError>,
) -> Response {
    let note = entries.as_ref().err().map(|&e| match e {
        ReadError::Denied => "The account running Zino cannot read the system journal. Add it to the systemd-journal group and restart Zino to see ZED events and scrub or TRIM unit messages. Live tasks do not need it.".into(),
        e => format!("Could not read the journal: {}.", describe(e)),
    });
    let rows = entries
        .as_ref()
        .map(|entries| {
            entries
                .iter()
                .rev()
                .map(|e| HistoryRow {
                    time: rfc3339(std::time::UNIX_EPOCH + std::time::Duration::from_micros(e.time)),
                    source: e.source,
                    subject: e
                        .unit
                        .clone()
                        .or_else(|| e.pool.clone())
                        .unwrap_or_default(),
                    message: e.message.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    let page_data = HistoryPage {
        nav: nav(found, None, false),
        rows,
        note,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_percent_encoded_but_keep_their_hierarchy() {
        assert_eq!(
            href("/datasets/", "tank/my data:1.0"),
            "/datasets/tank/my%20data:1.0"
        );
        assert_eq!(href("/pools/", "a%b?c#d"), "/pools/a%25b%3Fc%23d");
    }
}
