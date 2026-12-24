//! The page of one pool: space, devices, maintenance and features.

use std::collections::BTreeMap;
use std::fmt::Write;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::dashboard::{Row, row};
use super::dataset::{Action, ChildRow, children};
use super::icon::{self, DiskIcon, Icon};
use super::nav::{Branch, health, nav};
use super::panel::SCANS;
use super::{Control, Frame, href, missing, notice, page, reading, unreadable};
use zino_core::discovery::{Discovery, Vdev};
use zino_core::format::iec;
use zino_core::maintenance::Op;
use zino_system::metrics::{Device, Media};

/// A disk with its load during the last hour, oldest first, in percent.
pub(crate) struct Disk {
    pub(crate) device: Device,
    pub(crate) busy: Vec<Option<f32>>,
}

/// Disks by the path `zpool` reports.
pub(crate) type Disks = BTreeMap<String, Disk>;

/// The device nodes of a pool that surely still are its devices.
pub(crate) fn paths(root: &Vdev) -> Vec<String> {
    let mut paths = Vec::new();
    collect(root, &mut paths);
    paths
}

fn collect(vdev: &Vdev, paths: &mut Vec<String>) {
    paths.extend(vdev.open_path().map(str::to_owned));
    for child in vdev.vdevs.values() {
        collect(child, paths);
    }
}

struct VdevRow {
    name: String,
    /// The page of a disk.
    href: Option<String>,
    /// `None` for a group such as a mirror.
    icon: Option<DiskIcon>,
    kind: String,
    model: String,
    size: Option<(u64, String)>,
    state: String,
    class: &'static str,
    role: &'static str,
    depth: usize,
    /// The path of the load curve, and the newest value.
    activity: Option<String>,
    now: Option<String>,
    /// `None` if the pool does not count errors here.
    errors: Option<String>,
    failing: bool,
}

/// One top-level device or group with everything below it.
struct Group {
    role: &'static str,
    /// Empty for a single device.
    name: String,
    rows: Vec<VdevRow>,
}

impl Group {
    fn disks(&self) -> impl Iterator<Item = &VdevRow> {
        self.rows.iter().filter(|row| row.icon.is_some())
    }
}

/// Classes in the order of the page, with what they are for.
const ROLES: [(&str, &str); 6] = [
    ("normal", "Data"),
    ("special", "Special"),
    ("dedup", "Dedup"),
    ("log", "Log"),
    ("l2cache", "Cache"),
    ("spare", "Spare"),
];

fn groups(pool: &str, root: &Vdev, disks: &Disks) -> Vec<Group> {
    let order = |vdev: &Vdev| ROLES.iter().position(|(class, _)| *class == vdev.class);
    let mut top: Vec<_> = root.vdevs.values().collect();
    // Older readings name no class; those devices hold data.
    top.sort_by_key(|vdev| order(vdev).unwrap_or(0));
    top.into_iter()
        .map(|vdev| {
            let role = order(vdev).map_or("Data", |i| ROLES[i].1);
            let mut rows = Vec::new();
            flatten(pool, vdev, role, 0, disks, &mut rows);
            Group {
                role,
                name: match vdev.vdevs.is_empty() {
                    true => String::new(),
                    false => vdev.name.clone(),
                },
                rows,
            }
        })
        .collect()
}

fn flatten(
    pool: &str,
    vdev: &Vdev,
    role: &'static str,
    depth: usize,
    disks: &Disks,
    rows: &mut Vec<VdevRow>,
) {
    let disk = vdev.path.as_ref().and_then(|path| disks.get(path));
    let device = disk.map(|disk| &disk.device);
    let (icon, kind) = if vdev.vdevs.is_empty() {
        let (icon, kind) = look(vdev, device);
        (Some(icon), kind)
    } else {
        (None, vdev.vdev_type.clone())
    };
    let counts = [
        (&vdev.read_errors, "read"),
        (&vdev.write_errors, "write"),
        (&vdev.checksum_errors, "checksum"),
    ];
    let found: Vec<_> = counts
        .iter()
        .filter_map(|(count, name)| {
            let count = count.as_deref().filter(|count| *count != "0")?;
            Some(format!("{count} {name}"))
        })
        .collect();
    let counted = counts.iter().any(|(count, _)| count.is_some());
    let busy = disk.map(|disk| disk.busy.as_slice()).unwrap_or_default();
    // The current interval may not have a reading yet.
    let now = busy.iter().rev().take(2).flatten().next();
    rows.push(VdevRow {
        name: vdev.name.clone(),
        href: (vdev.vdev_type == "disk").then(|| super::disk::disk_href(pool, vdev.guid)),
        icon,
        kind,
        model: device.and_then(|d| d.model.clone()).unwrap_or_default(),
        size: device.and_then(|d| d.bytes).map(|n| (n, iec(n))),
        class: health(&vdev.state),
        state: vdev.state.clone(),
        role,
        depth,
        activity: busy.iter().any(Option::is_some).then(|| curve(busy)),
        now: now.map(|percent| format!("{percent:.0} %")),
        failing: !found.is_empty(),
        errors: counted.then(|| match found.is_empty() {
            true => "none".into(),
            false => found.join(", "),
        }),
    });
    for child in vdev.vdevs.values() {
        flatten(pool, child, role, depth + 1, disks, rows);
    }
}

/// The symbol and the words for a device.
pub(super) fn look(vdev: &Vdev, device: Option<&Device>) -> (DiskIcon, String) {
    let Some(device) = device else {
        let kind = match vdev.vdev_type.as_str() {
            "disk" => "Disk",
            "file" => "File",
            other => other,
        };
        return (icon::DISK, kind.into());
    };
    let inches = |kind: &str| match device.inches {
        Some(n) => format!("{kind} {}.{} in", n / 10, n % 10),
        None => kind.into(),
    };
    match device.media {
        Media::Hdd => (icon::HDD, inches("HDD")),
        Media::Ssd => (icon::SSD, inches("SSD")),
        Media::Nvme => (icon::NVME, "NVMe SSD".into()),
        Media::Virtual => (icon::DISK, "Virtual disk".into()),
    }
}

/// The filled curve in a box of one unit per interval and 100 units height.
pub(super) fn curve(points: &[Option<f32>]) -> String {
    let mut path = String::new();
    let mut open = false;
    for (x, point) in points.iter().enumerate() {
        // An interval without a reading stays empty.
        if let Some(percent) = point {
            let y = 100.0 - percent.clamp(0.0, 100.0);
            let start = if open { "" } else { &format!("M{x},100") };
            let _ = write!(path, "{start}V{y:.0}H{}", x + 1);
        } else if open {
            path.push_str("V100Z");
        }
        open = point.is_some();
    }
    if open {
        path.push_str("V100Z");
    }
    path
}

fn action(control: &Control) -> Action {
    Action {
        id: control.op,
        label: control.label,
        icon: match Op::parse(control.op) {
            Some(Op::ScrubPause | Op::TrimSuspend) => icon::PAUSE,
            Some(Op::ScrubStop | Op::TrimCancel) => icon::STOP,
            _ => icon::START,
        },
        href: control.action.clone(),
        fields: vec![("op", control.op.into())],
        reason: None,
    }
}

#[derive(Template)]
#[template(path = "pool.html")]
struct PoolPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    icon: Icon,
    name: &'a str,
    /// The last scan and TRIM with their class, and whether there are data errors.
    state: Vec<(String, &'static str)>,
    actions: Vec<Action>,
    more: Vec<Action>,
    summary: Option<Row>,
    summary_note: Option<String>,
    checkpoint: Option<String>,
    groups: &'a [Group],
    rows: Vec<&'a VdevRow>,
    topology_note: Option<String>,
    children: Vec<ChildRow>,
    compatibility: Option<String>,
    imported_readonly: Option<String>,
    flags: Vec<(String, String)>,
    features_note: Option<String>,
    root_dataset: Option<String>,
}

pub(crate) fn pool(
    found: &Discovery,
    frame: Frame<'_>,
    name: &str,
    controls: &[Control],
    disks: &Disks,
    facts: &zino_core::task::Facts,
) -> Response {
    let stale = &found.stale;
    let pools = reading(&found.pools, &stale.pools);
    let topology = reading(&found.status, &stale.status);
    let features = reading(&found.features, &stale.features);
    let datasets = reading(&found.datasets, &stale.datasets);
    let summary = pools.data.and_then(|p| p.iter().find(|p| p.name == name));
    let mut root = topology.data.and_then(|t| t.pools.get(name));
    let mut topology_note = topology.note("the pool topology");
    if let Some(error) = topology.data.and_then(|t| t.errors.get(name)) {
        topology_note = Some(unreadable("the topology of this pool", *error));
    }
    if let (Some(pool), Some(vdev)) = (summary, root)
        && pool.guid != vdev.guid
    {
        // A stale and a fresh reading can describe two different pools with this name.
        root = None;
        topology_note = Some(
            "The topology reading describes a different pool with this name. Refresh to try again."
                .into(),
        );
    }
    let Some(guid) = summary.map(|p| p.guid).or(root.map(|r| r.guid)) else {
        return match pools.data {
            Some(_) => missing(found, frame, "Pool", name),
            None => {
                let message = pools.note("pools").unwrap_or_default();
                notice(
                    found,
                    frame,
                    StatusCode::BAD_GATEWAY,
                    format!("Pool {name}"),
                    message,
                )
            }
        };
    };
    let groups = root
        .map(|root| groups(name, root, disks))
        .unwrap_or_default();
    let pool_features = features
        .data
        .and_then(|f| f.get(&guid))
        .filter(|f| f.name == name);
    let children = datasets
        .data
        .map(|all| {
            let properties = reading(&found.properties, &stale.properties).data;
            children(all, properties, name)
        })
        .unwrap_or_default();
    let root_dataset = datasets
        .data
        .filter(|d| d.contains_key(name))
        .map(|_| href("/datasets/", name));
    let mut actions: Vec<_> = controls.iter().map(action).collect();
    let mut state = Vec::new();
    for (label, kinds) in [("Scrub", SCANS), ("TRIM", &["TRIM"])] {
        state.push(match frame.panel.latest((name, &guid.to_string()), kinds) {
            Ok(work) => {
                let line = format!("{}: {}", work.kind, work.outcome(&work.ended));
                (line, work.class)
            }
            Err(none) => (format!("{label}: {none}"), ""),
        });
    }
    if facts.damaged {
        state.push(("Data errors: found".into(), "bad"));
    }
    let more = actions.split_off(actions.len().min(2));
    let page_data = PoolPage {
        nav: nav(found, Some(name), false),
        name,
        summary: summary.map(|p| row(p, topology.data)),
        summary_note: pools.note("pools"),
        checkpoint: facts
            .checkpoint
            .as_ref()
            .map(super::dashboard::checkpoint_text),
        icon: icon::POOL,
        rows: groups.iter().flat_map(|g| &g.rows).collect(),
        groups: &groups,
        children,
        actions,
        more,
        topology_note,
        compatibility: pool_features.and_then(|f| f.compatibility.clone()),
        imported_readonly: pool_features.and_then(|f| f.readonly.clone()),
        flags: pool_features
            .map(|f| f.flags.clone().into_iter().collect())
            .unwrap_or_default(),
        features_note: features.note("pool features"),
        root_dataset,
        state,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_open_devices_are_looked_up_and_a_spare_is_no_problem() {
        let leaf = |name: &str, state: &str| {
            serde_json::json!({
                "name": name, "guid": "1", "vdev_type": "disk", "state": state,
                "path": format!("/dev/{name}"),
            })
        };
        let root: Vdev = serde_json::from_value(serde_json::json!({
            "name": "tank", "guid": "1", "vdev_type": "root", "state": "DEGRADED",
            "vdevs": {
                "sda": leaf("sda", "ONLINE"), "sdb": leaf("sdb", "FAULTED"),
                "sdc": leaf("sdc", "OFFLINE"), "sdd": leaf("sdd", "REMOVED"),
                "sde": leaf("sde", "UNAVAIL"), "sdf": leaf("sdf", "INUSE"),
                "sdg": leaf("sdg", "AVAIL"),
            },
        }))
        .unwrap();
        assert_eq!(paths(&root), ["/dev/sda", "/dev/sdf", "/dev/sdg"]);
        let mut failed = Vec::new();
        super::super::dashboard::failed_members(&root, &mut failed);
        assert_eq!(
            failed,
            [
                "sdb is FAULTED",
                "sdc is OFFLINE",
                "sdd is REMOVED",
                "sde is UNAVAIL"
            ]
        );
    }

    #[test]
    fn a_gap_splits_the_curve() {
        assert_eq!(
            curve(&[Some(0.0), Some(60.4), None, Some(200.0)]),
            "M0,100V100H1V40H2V100ZM3,100V0H4V100Z"
        );
        assert_eq!(curve(&[None, None]), "");
    }
}
