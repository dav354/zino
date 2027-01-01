//! The page of one pool: its state, load, devices and properties.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::dashboard::{Row, row};
use super::dataset::Action;
use super::icon::{self, DiskIcon, Icon};
use super::nav::{Branch, State, health, nav};
use super::panel::SCANS;
use super::schedules::Table;
use super::{Control, Frame, Moment, href, missing, notice, page, reading, redundancy, unreadable};
use crate::web::upgrade::LABEL as UPGRADE;
use crate::workflow::upgrade::{suspended, unusable};
use zino_core::discovery::{Discovery, PoolFeatures, Vdev};
use zino_core::format::{iec, plural};
use zino_core::maintenance::Op;
use zino_core::schedule::Schedules;
use zino_core::seen::{Identity, Seen};
use zino_core::task::Facts;
use zino_core::upgrade::{self, Missing};
use zino_system::metrics::{Device, Media};

/// A disk with its load during the last hour, oldest first, in percent.
pub(crate) struct Disk {
    pub(crate) device: Device,
    pub(crate) busy: Vec<Option<f32>>,
}

/// Disks by the path `zpool` reports.
pub(crate) type Disks = BTreeMap<String, Disk>;

/// What disks say by their GUID, and whether missing answers are being read.
#[derive(Default)]
pub(crate) struct Heat {
    /// In °C.
    pub(crate) celsius: BTreeMap<u64, u64>,
    /// What SMART says against them.
    pub(crate) findings: BTreeMap<u64, String>,
    /// Those whose values could not be read.
    pub(crate) unread: BTreeSet<u64>,
    /// The helper answered for no disk.
    pub(crate) silent: bool,
    pub(crate) reading: bool,
}

impl Heat {
    /// Whether the dashboard names a disk of this pool.
    pub(crate) fn names(&self, root: &Vdev) -> bool {
        let named = |guid| self.findings.contains_key(guid) || self.unread.contains(guid);
        root.readable().iter().any(named)
    }

    /// `36 °C`, or `31 to 44 °C`. Empty without a value.
    pub(super) fn range(&self, root: &Vdev) -> String {
        let disks = root.readable();
        let found = disks.iter().filter_map(|guid| self.celsius.get(guid));
        match (found.clone().min(), found.max()) {
            (Some(low), Some(high)) if low < high => format!("{low} to {high} °C"),
            (_, Some(only)) => format!("{only} °C"),
            _ => String::new(),
        }
    }
}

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

/// The name to show for each disk of a pool, by its GUID. Everything else, such as commands
/// and links, uses the name and GUID of ZFS.
pub(super) type Names = BTreeMap<u64, String>;

/// Names up to this length stay as they are; others keep their serial number or only their end.
const SHORT: usize = 12;
const END: usize = 8;
/// The longest serial number of an ATA, NVMe or virtio disk.
const SERIAL: usize = 20;

/// The name of a disk, and the `-partN` behind it, as in `/dev/disk/by-id`.
fn partition(name: &str) -> (&str, &str) {
    let number = name.trim_end_matches(|c: char| c.is_ascii_digit());
    match number.strip_suffix("-part") {
        Some(disk) if !disk.is_empty() && number != name => name.split_at(disk.len()),
        _ => (name, ""),
    }
}

/// The serial number at the end of a name in `/dev/disk/by-id`.
fn serial(disk: &str) -> Option<&str> {
    let serial = match disk.split_once('-')? {
        ("virtio", serial) => serial,
        // Behind the model. NVMe adds a short number of the namespace.
        ("ata" | "nvme" | "scsi" | "usb", rest) => rest
            .rmatch_indices('_')
            .map(|(at, _)| &rest[at + 1..])
            .find(|end| end.chars().count() >= END)?,
        _ => return None,
    };
    (serial.chars().count() <= SERIAL).then_some(serial)
}

/// The name the kernel gives a found disk, else its serial number, else the end of `name`.
fn short(name: &str, device: Option<&str>) -> String {
    if let Some(device) = device {
        return device.into();
    }
    if name.chars().count() <= SHORT {
        return name.into();
    }
    let (disk, _) = partition(name);
    if let Some(serial) = serial(disk) {
        return serial.into();
    }
    match disk.chars().count().saturating_sub(END) {
        0 => disk.into(),
        cut => format!("…{}", disk.chars().skip(cut).collect::<String>()),
    }
}

/// Short names that tell all disks below `root` apart.
pub(super) fn names(root: &Vdev, disks: &Disks) -> Names {
    // A spare in use appears twice with one GUID.
    let mut leaves = BTreeMap::new();
    collect_leaves(root, &mut leaves);
    let mut names: Names = leaves
        .iter()
        .map(|(guid, vdev)| {
            let device = device(vdev, disks).map(|disk| disk.device.name.as_str());
            (*guid, short(&vdev.name, device))
        })
        .collect();
    // Equal names first show their partition, then all of the name, which can again equal a
    // short one.
    for whole in [false, true, true] {
        let mut uses = BTreeMap::new();
        for name in names.values() {
            *uses.entry(name.clone()).or_insert(0) += 1;
        }
        for (guid, name) in names.iter_mut().filter(|(_, name)| uses[*name] > 1) {
            let full = leaves[guid].name.as_str();
            match whole {
                true => full.clone_into(name),
                false => name.push_str(partition(full).1),
            }
        }
    }
    names
}

pub(super) fn collect_leaves<'a>(vdev: &'a Vdev, leaves: &mut BTreeMap<u64, &'a Vdev>) {
    if vdev.vdevs.is_empty() {
        leaves.insert(vdev.guid, vdev);
    }
    for child in vdev.vdevs.values() {
        collect_leaves(child, leaves);
    }
}

/// The disk behind a member, but not one that has taken the path of a missing member.
pub(super) fn device<'a>(vdev: &Vdev, disks: &'a Disks) -> Option<&'a Disk> {
    vdev.open_path().and_then(|path| disks.get(path))
}

/// What a disk says, or said when it last answered with that time.
pub(super) fn known(
    vdev: &Vdev,
    device: Option<&Device>,
    seen: &Seen,
) -> Option<(Identity, Option<u64>)> {
    if let Some(device) = device {
        let identity = Identity {
            model: device.model.clone(),
            serial: device.serial.clone(),
            bytes: device.bytes,
        };
        return Some((identity, None));
    }
    let disk = seen.disk(vdev.guid)?;
    Some((disk.identity.clone(), Some(disk.at)))
}

struct VdevRow {
    /// The name in ZFS.
    name: String,
    shown: String,
    /// The page of a disk.
    href: Option<String>,
    /// `None` for a group such as a mirror.
    icon: Option<DiskIcon>,
    kind: String,
    guid: u64,
    /// The number of disks for a group.
    model: String,
    serial: String,
    /// When the disk said this, if it does not answer now.
    remembered: Option<Moment>,
    size: Option<(u64, String)>,
    state: String,
    class: &'static str,
    /// How many disks of a group may fail.
    redundancy: Option<State>,
    celsius: Option<u64>,
    /// Empty below a group, which already names it.
    role: &'static str,
    depth: usize,
    /// Whether a group that can be folded starts open.
    open: Option<bool>,
    /// The path of the load curve, and the newest value.
    activity: Option<String>,
    now: Option<String>,
    /// Read, write and checksum errors; `None` if the pool does not count them here.
    errors: Option<String>,
    failing: bool,
    /// Whether SMART speaks against the disk.
    findings: bool,
}

impl VdevRow {
    /// The class of the symbol. ZFS alone may still call such a disk healthy.
    fn mark(&self) -> &'static str {
        match self.class {
            "ok" if self.findings => "warn",
            class => class,
        }
    }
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

/// With more disks, symbols get smaller and healthy groups start folded.
const MANY: usize = 12;

/// What the rows of one pool have in common.
struct Devices<'a> {
    pool: &'a str,
    disks: &'a Disks,
    names: &'a Names,
    heat: &'a Heat,
    seen: &'a Seen,
}

impl Devices<'_> {
    fn groups(&self, root: &Vdev) -> Vec<Group> {
        let order = |vdev: &Vdev| ROLES.iter().position(|(class, _)| *class == vdev.class);
        let mut top = self.sorted(root);
        // Older readings name no class; those devices hold data.
        top.sort_by_key(|vdev| order(vdev).unwrap_or(0));
        let groups = top.into_iter().map(|vdev| {
            let role = order(vdev).map_or("Data", |i| ROLES[i].1);
            let mut rows = Vec::new();
            self.flatten(vdev, 0, &mut rows);
            let healthy = rows.iter().all(|row| row.mark() == "ok" && !row.failing);
            let single = vdev.vdevs.is_empty();
            rows[0].role = role;
            rows[0].redundancy = (!single).then(|| redundancy::group(root, vdev));
            rows[0].open = (!single).then_some(!healthy || self.names.len() <= MANY);
            Group {
                role,
                name: match single {
                    true => String::new(),
                    false => vdev.name.clone(),
                },
                rows,
            }
        });
        groups.collect()
    }

    fn shown<'a>(&'a self, vdev: &'a Vdev) -> &'a str {
        match vdev.vdevs.is_empty() {
            true => self.names.get(&vdev.guid).unwrap_or(&vdev.name),
            false => &vdev.name,
        }
    }

    /// The members of `vdev` by the names on the page: `sdb` before `sdaa`.
    fn sorted<'a>(&self, vdev: &'a Vdev) -> Vec<&'a Vdev> {
        let mut members: Vec<_> = vdev.vdevs.values().collect();
        members.sort_by_cached_key(|member| {
            let name = self.shown(member);
            (name.len(), name.to_owned())
        });
        members
    }

    fn flatten(&self, vdev: &Vdev, depth: usize, rows: &mut Vec<VdevRow>) {
        let disk = device(vdev, self.disks);
        let device = disk.map(|disk| &disk.device);
        let known = known(vdev, device, self.seen);
        let said = known.as_ref().map(|(said, _)| said);
        let (icon, kind, model) = if vdev.vdevs.is_empty() {
            let (icon, kind) = look(vdev, device);
            let model = said.and_then(|said| said.model.clone());
            (Some(icon), kind, model.unwrap_or_default())
        } else {
            let mut leaves = BTreeMap::new();
            collect_leaves(vdev, &mut leaves);
            let disks = plural(leaves.len() as u64, "disk");
            (None, vdev.vdev_type.clone(), disks)
        };
        let counts = [&vdev.read_errors, &vdev.write_errors, &vdev.checksum_errors];
        let counts = counts.map(|count| count.as_deref().unwrap_or("?"));
        let counted = counts.iter().any(|count| *count != "?");
        let busy = disk.map(|disk| disk.busy.as_slice()).unwrap_or_default();
        // The current interval may not have a reading yet.
        let now = busy.iter().rev().take(2).flatten().next();
        rows.push(VdevRow {
            name: vdev.name.clone(),
            shown: self.shown(vdev).to_owned(),
            href: (vdev.vdev_type == "disk").then(|| super::disk::disk_href(self.pool, vdev.guid)),
            icon,
            kind,
            guid: vdev.guid,
            model,
            serial: said
                .and_then(|said| said.serial.clone())
                .unwrap_or_default(),
            size: said.and_then(|said| said.bytes).map(|n| (n, iec(n))),
            remembered: known.and_then(|(_, at)| at).map(Moment::from),
            class: health(&vdev.state),
            state: vdev.state.clone(),
            redundancy: None,
            celsius: self.heat.celsius.get(&vdev.guid).copied(),
            role: "",
            depth,
            open: None,
            activity: busy.iter().any(Option::is_some).then(|| curve(busy)),
            now: now.map(|percent| format!("{percent:.0} %")),
            failing: counts.iter().any(|count| !matches!(*count, "0" | "?")),
            findings: self.heat.findings.contains_key(&vdev.guid),
            errors: counted.then(|| counts.join(" / ")),
        });
        for child in self.sorted(vdev) {
            self.flatten(child, depth + 1, rows);
        }
    }
}

/// The symbol and the words for a device.
pub(super) fn look(vdev: &Vdev, device: Option<&Device>) -> (DiskIcon, String) {
    let Some(device) = device else {
        let kind = match vdev.vdev_type.as_str() {
            "disk" => "Disk",
            "file" => "File",
            "dspare" => "Distributed spare",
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

struct Flag {
    name: String,
    state: String,
    /// What the feature is for.
    about: String,
}

fn flags(pool: &PoolFeatures, host: &upgrade::Host) -> Vec<Flag> {
    let about = |flag: &str| {
        let name = flag.strip_prefix("feature@")?;
        Some(host.about.as_ref().ok()?.get(name)?.text.clone())
    };
    let flags = pool.flags.iter().map(|(name, state)| Flag {
        name: name.clone(),
        state: state.clone(),
        about: about(name).unwrap_or_default(),
    });
    flags.collect()
}

/// What the pool lacks in words, and whether an upgrade enables any of it.
fn lacks(pool: &PoolFeatures, host: &upgrade::Host) -> (Vec<String>, bool) {
    let missing = match Missing::of(pool, host) {
        Ok(missing) => missing,
        Err(upgrade::Refused::Compatibility(file)) => return (vec![unusable(&file)], false),
        Err(upgrade::Refused::Read(error)) => {
            return (vec![unreadable("the compatibility files", error)], false);
        }
        Err(_) => return (Vec::new(), false),
    };
    let lines = [
        (
            "Not enabled, although the installed OpenZFS supports them",
            &missing.upgrade,
        ),
        (
            "Enabled only by `zpool set`, never by an upgrade",
            &missing.manual,
        ),
    ];
    let lines = lines.into_iter().filter(|(_, names)| !names.is_empty());
    let lines = lines.map(|(what, names)| format!("{what}: `{}`.", names.join("`, `")));
    (lines.collect(), !missing.upgrade.is_empty())
}

#[derive(Template)]
#[template(path = "pool.html")]
struct PoolPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    icon: Icon,
    name: &'a str,
    /// Short facts with their name and class.
    facts: Vec<(&'static str, String, &'static str)>,
    actions: Vec<Action>,
    more: Vec<Action>,
    summary: Option<Row>,
    summary_note: Option<String>,
    trouble: String,
    checkpoint: Option<String>,
    groups: &'a [Group],
    many: bool,
    rows: Vec<&'a VdevRow>,
    topology_note: Option<String>,
    /// How many disks there are and how warm; `reading` says that values are still missing.
    count: String,
    celsius: String,
    reading: bool,
    /// Their names in the kernel, for the chart.
    drives: Option<String>,
    compatibility: Option<String>,
    imported_readonly: Option<String>,
    flags: Vec<Flag>,
    /// What the installed OpenZFS supports and the pool lacks.
    lacks: Vec<String>,
    features_note: Option<String>,
    root_dataset: Option<String>,
    schedules: Table,
    /// The kinds of schedule that it can have.
    add: Vec<Action>,
}

/// What is known about a pool besides its inventory.
pub(crate) struct Known<'a> {
    pub(crate) disks: &'a Disks,
    pub(crate) seen: &'a Seen,
    pub(crate) heat: &'a Heat,
    pub(crate) facts: Option<&'a Facts>,
    pub(crate) schedules: &'a Schedules,
    pub(crate) features: &'a upgrade::Host,
    pub(crate) may_change: bool,
}

pub(crate) fn pool(
    found: &Discovery,
    frame: Frame<'_>,
    name: &str,
    controls: &[Control],
    known: &Known<'_>,
) -> Response {
    let Known {
        disks,
        seen,
        heat,
        facts,
        schedules,
        features: host,
        may_change,
    } = *known;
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
    let names = root.map(|root| names(root, disks)).unwrap_or_default();
    let devices = Devices {
        pool: name,
        disks,
        names: &names,
        heat,
        seen,
    };
    let groups = root.map(|root| devices.groups(root)).unwrap_or_default();
    let pool_features = features
        .data
        .and_then(|f| f.get(&guid))
        .filter(|f| f.name == name);
    let root_dataset = datasets
        .data
        .filter(|d| d.contains_key(name))
        .map(|_| href("/datasets/", name));
    let mut actions: Vec<_> = controls.iter().map(action).collect();
    let mut lines = Vec::new();
    if let Some(root) = root {
        let State { mut text, class } = redundancy::sentence(root);
        let spares = root.vdevs.values().filter(|vdev| vdev.state == "AVAIL");
        match spares.count() {
            0 => {}
            n => text.push_str(&format!(", {} ready", plural(n as u64, "spare"))),
        }
        lines.push(("Redundancy", text, class));
    }
    for (label, kinds) in [("Scrub", SCANS), ("TRIM", &["TRIM"])] {
        lines.push(match frame.panel.latest((name, &guid.to_string()), kinds) {
            Ok(work) => {
                let outcome = work.outcome(found.observed_at, true);
                let outcome = match work.kind == label {
                    true => outcome,
                    false => format!("{} {outcome}", work.kind),
                };
                (label, outcome, work.class)
            }
            Err(none) => (label, none.into(), ""),
        });
    }
    if let Some(facts) = facts {
        lines.push(match facts.damaged {
            true => ("Data errors", "found".into(), "bad"),
            false => ("Data errors", "none".into(), ""),
        });
    }
    let drives: BTreeSet<_> = root
        .map(paths)
        .unwrap_or_default()
        .iter()
        .filter_map(|path| Some(disks.get(path)?.device.name.clone()))
        .collect();
    let mut more = actions.split_off(actions.len().min(2));
    let (lacks, upgrades) = pool_features
        .map(|pool| lacks(pool, host))
        .unwrap_or_default();
    if upgrades && may_change {
        more.push(Action {
            id: "upgrade",
            label: UPGRADE,
            icon: icon::START,
            href: "/upgrade".into(),
            fields: vec![("pool", name.into())],
            reason: pool_features
                .filter(|found| upgrade::suspended(found))
                .map(|_| suspended(name)),
        });
    }
    let page_data = PoolPage {
        nav: nav(found, Some(name), false),
        name,
        summary: summary.map(|p| row(p, topology.data)),
        summary_note: pools.note("pools"),
        trouble: root
            .filter(|root| root.state != "ONLINE")
            .map(|root| super::dashboard::trouble(root, &names))
            .unwrap_or_default(),
        checkpoint: facts
            .and_then(|facts| facts.checkpoint.as_ref())
            .map(|checkpoint| super::dashboard::checkpoint_text(checkpoint, found.observed_at)),
        icon: icon::POOL,
        rows: groups.iter().flat_map(|g| &g.rows).collect(),
        groups: &groups,
        many: names.len() > MANY,
        count: plural(names.len() as u64, "disk"),
        celsius: root.map(|root| heat.range(root)).unwrap_or_default(),
        reading: heat.reading,
        drives: (!drives.is_empty()).then(|| Vec::from_iter(drives).join(" ")),
        actions,
        more,
        topology_note,
        compatibility: pool_features.and_then(|f| f.compatibility.clone()),
        imported_readonly: pool_features.and_then(|f| f.readonly.clone()),
        flags: pool_features
            .map(|pool| flags(pool, host))
            .unwrap_or_default(),
        lacks,
        features_note: features.note("pool features"),
        root_dataset,
        schedules: Table::of_pool(schedules, name, may_change),
        add: match may_change {
            true => super::schedules::add(name, facts, schedules.smartctl),
            false => Vec::new(),
        },
        facts: lines,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str) -> Disk {
        let device = Device {
            name: name.into(),
            media: Media::Ssd,
            inches: None,
            bytes: None,
            model: None,
            serial: None,
        };
        let busy = Vec::new();
        Disk { device, busy }
    }

    #[test]
    fn one_temperature_is_no_range() {
        let disk = |guid: &str| serde_json::json!({ "name": guid, "guid": guid, "vdev_type": "disk", "state": "ONLINE", "path": "/dev/x" });
        let root: Vdev = serde_json::from_value(serde_json::json!({
            "name": "tank", "guid": "1", "vdev_type": "root", "state": "ONLINE",
            "vdevs": { "2": disk("2"), "3": disk("3") },
        }))
        .unwrap();
        for (known, text) in [
            (&[][..], ""),
            (&[(2, 31)], "31 °C"),
            (&[(2, 31), (3, 31)], "31 °C"),
            (&[(2, 44), (3, 31)], "31 to 44 °C"),
            (&[(4, 31)], ""),
        ] {
            let celsius = known.iter().copied().collect();
            let heat = Heat {
                celsius,
                ..Heat::default()
            };
            assert_eq!(heat.range(&root), text);
        }
    }

    #[test]
    fn only_open_devices_are_looked_up_and_a_spare_is_no_problem() {
        let leaf = |name: &str, state: &str| {
            serde_json::json!({
                "name": name, "guid": name.as_bytes()[2].to_string(), "vdev_type": "disk",
                "state": state,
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
        let taken = Disks::from([("/dev/sdb".into(), found("sdb"))]);
        assert!(device(&root.vdevs["sdb"], &taken).is_none());
        let mut failed = Vec::new();
        let names = names(&root, &Disks::new());
        super::super::dashboard::failed_members(&root, &names, &mut failed);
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
    fn a_short_name_is_the_disk_of_the_kernel_its_serial_or_the_end_of_the_name() {
        for (name, device, expected) in [
            (
                "ata-INTEL_SSDSC2BB160G4_BTWL1234567A890XYZ-part3",
                Some("sda"),
                "sda",
            ),
            (
                "ata-INTEL_SSDSC2BB160G4_BTWL1234567A890XYZ-part3",
                None,
                "BTWL1234567A890XYZ",
            ),
            (
                "scsi-0QEMU_QEMU_HARDDISK_BACKUP-HDD-02",
                None,
                "BACKUP-HDD-02",
            ),
            ("virtio-BACKUP-HDD-02", None, "BACKUP-HDD-02"),
            (
                "nvme-Samsung_SSD_980_PRO_S5GZNX0R123456A_1",
                None,
                "S5GZNX0R123456A_1",
            ),
            // Longer than a serial number.
            ("ata-X_012345678901234567890", None, "…34567890"),
            ("scsi-35000c500a1b2c3d4", None, "…a1b2c3d4"),
            ("nvme-eui.0025385b21404321-part1", None, "…21404321"),
            ("wwn-0x5000c500a1b2c3d4", None, "…a1b2c3d4"),
            ("5e3a7c1e-93d0-4a43-b1a6-0d2f7f3c9b11", None, "…7f3c9b11"),
            ("sda", None, "sda"),
            ("sda1", Some("sda"), "sda"),
            ("/var/tmp/pool/disk-a", None, "…l/disk-a"),
            ("16868128235803519657", None, "…03519657"),
            ("Größe-Übung-Straße-Ärger", None, "…ße-Ärger"),
            // Nothing but digits or a partition is still a name.
            ("-part1", None, "-part1"),
            ("disk-part123456", None, "disk"),
        ] {
            assert_eq!(short(name, device), expected, "{name}");
        }
    }

    #[test]
    fn short_names_tell_all_disks_of_a_pool_apart() {
        let shown = |members: &[(&str, Option<&str>)]| {
            let mut disks = Disks::new();
            let mut vdevs = serde_json::Map::new();
            for (n, (name, device)) in members.iter().enumerate() {
                let path = format!("/dev/disk/by-id/{name}");
                vdevs.insert(
                    (*name).into(),
                    serde_json::json!({
                        "name": name, "guid": n.to_string(), "vdev_type": "disk",
                        "state": "ONLINE", "path": path,
                    }),
                );
                if let Some(kernel) = device {
                    disks.insert(path, found(kernel));
                }
            }
            let root: Vdev = serde_json::from_value(serde_json::json!({
                "name": "tank", "guid": "99", "vdev_type": "root", "state": "ONLINE",
                "vdevs": vdevs,
            }))
            .unwrap();
            names(&root, &disks).into_values().collect::<Vec<_>>()
        };
        let one_disk = [
            ("nvme-X_1234567890-part1", Some("nvme0n1")),
            ("nvme-X_1234567890-part2", Some("nvme0n1")),
            ("ata-Y_1234567890", Some("sda")),
        ];
        assert_eq!(shown(&one_disk), ["nvme0n1-part1", "nvme0n1-part2", "sda"]);
        // Without a partition in the name, all of it is needed.
        assert_eq!(
            shown(&[("sda1", Some("sda")), ("sda2", Some("sda"))]),
            ["sda1", "sda2"]
        );
        let same_end = [("ata-A_0000012345678", None), ("ata-B_0000012345678", None)];
        assert_eq!(shown(&same_end), same_end.map(|(name, _)| name));
        // A missing disk that ZFS still calls sda is not the one that is sda now.
        let taken = [("sda", None), ("ata-Y_1234567890", Some("sda"))];
        assert_eq!(shown(&taken), ["sda", "ata-Y_1234567890"]);
    }

    #[test]
    fn disks_in_use_as_a_spare_stay_below_their_mirror() {
        let status = include_str!(
            "../../../../tests/fixtures/proxmox-9.3/openzfs-2.4.4/spare-in-use-status.json"
        );
        let status: serde_json::Value = serde_json::from_str(status).unwrap();
        let root = status["pools"]["classes"]["vdevs"]["classes"].clone();
        let root: Vdev = serde_json::from_value(root).unwrap();
        let disks = Disks::new();
        let devices = Devices {
            pool: "classes",
            disks: &disks,
            names: &names(&root, &disks),
            heat: &Heat::default(),
            seen: &Seen::default(),
        };
        let groups = devices.groups(&root);
        let rows: Vec<_> = groups[0]
            .rows
            .iter()
            .map(|r| (r.depth, &*r.shown))
            .collect();
        assert_eq!(
            rows,
            [
                (0, "mirror-0"),
                (1, "spare-0"),
                (2, "…lasses/a"),
                (2, "…lasses/f"),
                (1, "…lasses/b"),
            ]
        );
        assert_eq!(groups[0].rows[0].model, "3 disks");
        assert_eq!(groups[0].rows[0].open, Some(true));
        assert!(groups[0].rows[1].open.is_none());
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
