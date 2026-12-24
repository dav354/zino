//! The dashboard: what needs attention, the pools and the largest datasets.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::nav::{Branch, health, nav};
use super::panel::SCANS;
use super::pool::{Disks, Names, names};
use super::{Frame, href, page, reading};
use crate::messages::explain;
use zino_core::dataset::Dataset;
use zino_core::discovery::{Discovery, Topology, Vdev};
use zino_core::format::{iec, rfc3339};
use zino_core::task::{self};
use zino_core::zpool::{PoolSummary, ReadError};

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

/// Something the operator should look at, with the page that shows it.
pub(super) struct Problem {
    title: String,
    text: String,
    href: String,
}

/// Why an existing checkpoint matters.
pub(super) fn checkpoint_text(checkpoint: &task::Checkpoint) -> String {
    let since = checkpoint.since.map_or(String::new(), |secs| {
        let at = rfc3339(UNIX_EPOCH + Duration::from_secs(secs));
        format!("Exists since {at}. ")
    });
    format!(
        "{since}Holds {} and blocks changes to the devices until it is discarded.",
        iec(checkpoint.bytes)
    )
}

/// What needs attention in each pool, in the order of the list.
pub(super) fn problems(
    found: &Discovery,
    rows: &[Row],
    facts: &BTreeMap<String, task::Facts>,
    disks: &Disks,
) -> Vec<Problem> {
    let status = reading(&found.status, &found.stale.status).data;
    let mut problems = Vec::new();
    for row in rows {
        if row.health != "ONLINE" {
            let mut members = Vec::new();
            if let Some(root) = status.and_then(|s| s.pools.get(&row.name)) {
                failed_members(root, &names(root, disks), &mut members);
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
        if row.full {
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
pub(super) fn failed_members(vdev: &Vdev, names: &Names, members: &mut Vec<String>) {
    if vdev.vdevs.is_empty() && health(&vdev.state) != "ok" {
        let name = names.get(&vdev.guid).unwrap_or(&vdev.name);
        members.push(format!("{name} is {}", vdev.state));
    }
    for child in vdev.vdevs.values() {
        failed_members(child, names, members);
    }
}

/// A dataset with the space it uses without its children, so that nothing is listed twice.
pub(super) struct Largest {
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
    let mut own: BTreeMap<_, _> = datasets
        .iter()
        .map(|(name, dataset)| (name.as_str(), dataset.used_bytes))
        .collect();
    for (name, dataset) in datasets {
        let parent = name.rsplit_once('/').map(|(parent, _)| parent);
        if let Some(bytes) = parent.and_then(|parent| own.get_mut(parent)) {
            *bytes = bytes.saturating_sub(dataset.used_bytes);
        }
    }
    let mut own: Vec<_> = own.into_iter().collect();
    own.sort_by_key(|(_, bytes)| Reverse(*bytes));
    own.truncate(LARGEST);
    let most = own.first().map_or(0, |(_, bytes)| *bytes);
    own.into_iter()
        .map(|(name, bytes)| Largest {
            name: name.into(),
            href: href("/datasets/", name),
            used: iec(bytes),
            bytes,
            share: share(bytes, most, 1000),
        })
        .collect()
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
    facts: &BTreeMap<String, task::Facts>,
    disks: &Disks,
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
        match frame.panel.latest((&row.name, &row.guid), SCANS) {
            Ok(scan) => {
                let day = scan.ended.split('T').next().unwrap_or_default();
                row.scan = format!("{} {}", scan.kind, scan.outcome(day));
                row.scan_class = scan.class;
            }
            Err(none) => row.scan = none.into(),
        }
    }
    let page_data = Dashboard {
        nav: nav(found, None, false),
        problems: problems(found, &rows, facts, disks),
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

#[cfg(test)]
mod tests {
    use super::*;
    use zino_core::dataset::{DatasetKind, Property, Source};

    #[test]
    fn a_parent_counts_with_its_own_data_but_not_with_its_children() {
        let dataset = |used_bytes| Dataset {
            guid: 1,
            kind: DatasetKind::Filesystem {
                mounted: false,
                mountpoint: Property {
                    value: "none".into(),
                    source: Source::Default,
                },
            },
            used_bytes,
            available_bytes: 0,
            referenced_bytes: 0,
        };
        let datasets = [
            ("tank", 100),
            ("tank/a", 90),
            ("tank/a/b", 20),
            ("tank/a/b/c", 15),
            ("tank/a-b", 9),
        ];
        let datasets = datasets.map(|(name, used)| (name.to_owned(), dataset(used)));
        let rows = largest(Some(&BTreeMap::from(datasets)));
        let own: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.bytes)).collect();
        assert_eq!(
            own,
            [
                ("tank/a", 70),
                ("tank/a/b/c", 15),
                ("tank/a-b", 9),
                ("tank/a/b", 5),
                ("tank", 1),
            ]
        );
    }
}
