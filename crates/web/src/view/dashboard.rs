//! The dashboard: the host, what needs attention and the pools.

use std::collections::BTreeMap;
use std::time::SystemTime;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::attention::{Count, List, Problem, Trouble};
use super::nav::{Branch, State, health, nav};
use super::panel::SCANS;
use super::pool::{Disks, Heat, Names, collect_leaves, names};
use super::{Frame, href, page, reading, redundancy};
use crate::messages::explain;
use zino_core::discovery::{Discovery, Topology, Vdev};
use zino_core::format::{ago, duration, iec, plural, unix};
use zino_core::redundancy::Redundancy;
use zino_core::task::{self};
use zino_core::zpool::{PoolSummary, ReadError};
use zino_system::host::About;

pub(super) struct Check {
    pub(super) label: &'static str,
    pub(super) state: &'static str,
    pub(super) text: String,
}

/// `part` of `total` in units of `scale`, never more than the whole.
pub(super) fn share(part: u64, total: u64, scale: u64) -> u64 {
    let units = u128::from(part) * u128::from(scale) / u128::from(total.max(1));
    u64::try_from(units).unwrap_or(scale).min(scale)
}

/// From here on ZFS has less room to place data well.
const NEARLY_FULL: u64 = 80;

/// Why an existing checkpoint matters.
pub(super) fn checkpoint_text(checkpoint: &task::Checkpoint, now: SystemTime) -> String {
    let since = checkpoint.since.map_or(String::new(), |then| {
        format!("Created {}. ", ago(unix(now), then))
    });
    format!(
        "{since}Holds {} and blocks changes to the devices until it is discarded.",
        iec(checkpoint.bytes)
    )
}

/// What needs attention in each pool, in the order of the list.
pub(super) fn problems(
    found: &Discovery,
    facts: &BTreeMap<String, task::Facts>,
    disks: &Disks,
) -> Vec<Problem> {
    let pools = reading(&found.pools, &found.stale.pools).data;
    let status = reading(&found.status, &found.stale.status).data;
    let mut problems = Vec::new();
    for row in pools.into_iter().flatten().map(|pool| row(pool, status)) {
        if row.health != "ONLINE" {
            let root = status.and_then(|s| s.pools.get(&row.name));
            let failed = |state: &str| health(state) == "bad";
            let hurt = |root: &Vdev| {
                let mut disks = BTreeMap::new();
                collect_leaves(root, &mut disks);
                Redundancy::of_pool(root).is_some_and(Redundancy::reduced)
                    || disks.values().any(|disk| failed(&disk.state))
            };
            let members = root.map(failed_guids).unwrap_or_default();
            problems.push(Problem {
                trouble: Trouble::Pool {
                    hurt: failed(&row.health) || root.is_some_and(hurt),
                },
                key: format!("state:{}:{}:{members}", row.guid, row.health),
                title: format!("{} is {}", row.name, row.health),
                text: root.map_or(String::new(), |root| trouble(root, &names(root, disks))),
                href: row.href.clone(),
                page: "pool",
            });
        }
        let facts = facts.get(&row.name);
        if facts.is_some_and(|f| f.damaged) {
            problems.push(Problem {
                trouble: Trouble::Damage,
                key: format!("errors:{}", row.guid),
                title: format!("{} has data errors", row.name),
                text: "Some files or metadata could not be read. zpool status -v lists them."
                    .into(),
                href: row.href.clone(),
                page: "pool",
            });
        }
        if let Some(checkpoint) = facts.and_then(|f| f.checkpoint.as_ref()) {
            problems.push(Problem {
                trouble: Trouble::Checkpoint,
                key: format!("checkpoint:{}:{:?}", row.guid, checkpoint.since),
                title: format!("{} has a checkpoint", row.name),
                text: checkpoint_text(checkpoint, found.observed_at),
                href: row.href.clone(),
                page: "pool",
            });
        }
        if row.full {
            problems.push(Problem {
                trouble: Trouble::Space,
                key: format!("full:{}:{}", row.guid, stage(row.percent)),
                title: format!("{} is {} % full", row.name, row.percent),
                text: format!("{} free. Writes get slower as the pool fills up.", row.free),
                href: row.href.clone(),
                page: "pool",
            });
        }
    }
    problems
}

/// Which disks fail and what that means for their groups.
pub(super) fn trouble(root: &Vdev, names: &Names) -> String {
    let mut members = Vec::new();
    failed_members(root, names, &mut members);
    let failed = (!members.is_empty()).then(|| format!("{}.", members.join(", ")));
    let lines: Vec<_> = failed
        .into_iter()
        .chain(redundancy::consequences(root))
        .collect();
    lines.join(" ")
}

/// The devices that are not healthy, so that one more of them is another problem.
fn failed_guids(root: &Vdev) -> String {
    let mut leaves = BTreeMap::new();
    collect_leaves(root, &mut leaves);
    let failed = leaves
        .iter()
        .filter(|(_, disk)| health(&disk.state) != "ok");
    let failed: Vec<_> = failed.map(|(guid, _)| guid.to_string()).collect();
    failed.join(",")
}

/// A pool that fills up further warns again.
fn stage(percent: u64) -> u64 {
    match percent {
        95.. => 95,
        90.. => 90,
        _ => NEARLY_FULL,
    }
}

/// Devices that explain an unhealthy pool, without the groups above them.
pub(super) fn failed_members(vdev: &Vdev, names: &Names, members: &mut Vec<String>) {
    if vdev.vdevs.is_empty() && health(&vdev.state) != "ok" {
        let name = names.get(&vdev.guid).unwrap_or(&vdev.name);
        members.push(format!("{name} is {}", vdev.state));
    }
    for child in vdev.vdevs.values() {
        failed_members(child, names, members);
    }
}

pub(crate) struct Row {
    pub(super) name: String,
    href: String,
    pub(super) guid: String,
    pub(super) health: String,
    pub(super) class: &'static str,
    pub(super) size_bytes: u64,
    pub(super) allocated_bytes: u64,
    pub(super) free_bytes: u64,
    pub(super) size: String,
    pub(super) allocated: String,
    pub(super) free: String,
    pub(super) percent: u64,
    pub(super) full: bool,
    /// Width of the bar out of 1000.
    pub(super) share: u64,
    /// Which disks may still fail, and how the present ones are.
    redundancy: Option<State>,
    disks: Option<State>,
    /// From the coldest to the warmest disk.
    celsius: String,
    /// The latest scrub or resilver the pool remembers.
    scan: String,
    scan_class: &'static str,
}

impl From<&PoolSummary> for Row {
    fn from(pool: &PoolSummary) -> Self {
        let percent = share(pool.allocated_bytes, pool.size_bytes, 100);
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
            percent,
            full: percent >= NEARLY_FULL,
            share: share(pool.allocated_bytes, pool.size_bytes, 1000),
            redundancy: None,
            disks: None,
            celsius: String::new(),
            scan: String::new(),
            scan_class: "",
        }
    }
}

/// The listing alone never presents a pool with unreadable status as healthy.
pub(super) fn row(pool: &PoolSummary, topology: Option<&Topology>) -> Row {
    let mut row = Row::from(pool);
    if topology.is_some_and(|t| t.errors.contains_key(&pool.name)) {
        if row.class == "ok" {
            row.class = "warn";
        }
        row.health.push_str(" (status unreadable)");
    }
    row
}

/// `7 healthy`, or how many of them are not. ZFS alone does not call a disk healthy that SMART
/// speaks against.
fn disks(root: &Vdev, findings: &BTreeMap<u64, String>) -> State {
    let mut leaves = BTreeMap::new();
    collect_leaves(root, &mut leaves);
    let total = leaves.len();
    let mut bad: Vec<_> = leaves.values().map(|disk| disk.state.as_str()).collect();
    bad.retain(|state| health(state) != "ok");
    let warned = leaves
        .keys()
        .filter(|guid| findings.contains_key(guid))
        .count();
    let warned = (warned > 0).then(|| format!("{warned} with SMART findings"));
    let failed = bad.first().map(|&first| {
        let what = match bad.iter().all(|state| *state == first) {
            true => first.to_lowercase(),
            false => "not healthy".into(),
        };
        (format!("{} of {total} {what}", bad.len()), health(first))
    });
    let (text, class) = match (failed, warned) {
        (None, None) => (format!("{total} healthy"), ""),
        (None, Some(warned)) => (format!("{total} online, {warned}"), "warn"),
        (Some(failed), None) => failed,
        (Some((text, class)), Some(warned)) => (format!("{text}, {warned}"), class),
    };
    State { text, class }
}

/// System, kernel, OpenZFS and time since the start, as far as they are known.
fn about(host: About, found: &Discovery) -> String {
    let zfs = found.versions.userland.as_ref().ok();
    let zfs = zfs.and_then(|version| version.strip_prefix("zfs-")?.split('-').next());
    let up = host.up.map(|secs| match secs / 86400 {
        0 => duration(secs),
        days => plural(days, "day"),
    });
    let parts = [
        host.system,
        host.kernel.map(|kernel| format!("kernel {kernel}")),
        zfs.map(|version| format!("OpenZFS {version}")),
        up.map(|time| format!("up {time}")),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct Dashboard<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    about: String,
    reading: bool,
    rows: Vec<Row>,
    note: Option<String>,
    stale: bool,
    not_installed: bool,
    list: List,
    may_judge: bool,
    /// How many disks SMART speaks against, as this page knows it.
    findings: usize,
    /// When the page asks for itself again.
    again: &'static str,
}

impl Dashboard<'_> {
    fn quiet(&self) -> bool {
        self.list.count() == Count::default() && !self.list.waiting
    }
}

/// Neither tool is there, so every reading fails for the same reason.
pub(super) fn not_installed(found: &Discovery) -> bool {
    let missing = Some(ReadError::Unavailable);
    found.versions.userland.as_ref().err().copied() == missing
        && found.pools.as_ref().err().copied() == missing
}

/// Failed probes, with those that failed for the same reason in one line.
pub(super) fn failures(checks: Vec<Check>) -> Vec<(String, Check)> {
    let mut failures: Vec<(String, Check)> = Vec::new();
    for check in checks {
        // The pool list has its own note above the table.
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
pub(super) fn checks(found: &Discovery) -> Vec<Check> {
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
    list: List,
    heat: &Heat,
    may_judge: bool,
    host: About,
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
        let root = topology.and_then(|t| t.pools.get(&row.name));
        row.redundancy = root.map(redundancy::brief);
        row.disks = root.map(|root| disks(root, &heat.findings));
        row.celsius = root.map(|root| heat.range(root)).unwrap_or_default();
        match frame.panel.latest((&row.name, &row.guid), SCANS) {
            Ok(scan) => {
                let outcome = scan.outcome(found.observed_at, false);
                row.scan = match scan.kind.as_str() {
                    "Scrub" => outcome,
                    other => format!("{other} {outcome}"),
                };
                row.scan_class = scan.class;
            }
            Err(none) => row.scan = none.into(),
        }
    }
    let page_data = Dashboard {
        may_judge,
        nav: nav(found, None, false),
        about: about(host, found),
        reading: heat.reading,
        findings: heat.findings.len(),
        again: match list.waiting {
            false => "refresh",
            true => "refresh, load delay:2s",
        },
        rows,
        note: pools.note("pools"),
        stale: pools.since.is_some(),
        not_installed: not_installed(found),
        list,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pool_that_fills_up_warns_in_three_stages() {
        let stages = [80, 89, 90, 94, 95, 100].map(stage);
        assert_eq!(stages, [80, 80, 90, 90, 95, 95]);
    }
}
