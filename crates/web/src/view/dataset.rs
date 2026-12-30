//! The dataset page: header, toolbar and one tab per URL.

use std::collections::BTreeMap;
use std::time::SystemTime;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::icon::{self, Icon};
use super::nav::{Branch, State, nav};
use super::{Crumb, Frame, Moment, aria, href, missing, notice, page, reading, schedules, shares};
use crate::messages::{at_work, describe, explain, source};
use shares::PermissionRow;
use zino_core::change::{Job, JobStep, Setting, all_settings};
use zino_core::dataset::{
    Dataset, DatasetKind, DatasetProperties, Dependencies, Property, Settable, SizedSnapshots,
};
use zino_core::discovery::Discovery;
use zino_core::format::{ago, iec, unix};
use zino_core::schedule::Schedules;
use zino_core::share::Shares;
use zino_core::zpool::ReadError;

/// A section of the dataset page, selected by `?tab=`. A path suffix could be a child dataset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Overview,
    Snapshots,
    /// Only where the host can share a filesystem.
    Sharing,
    Schedules,
}

const TABS: [(Tab, &str, &str); 4] = [
    (Tab::Overview, "overview", "Overview"),
    (Tab::Snapshots, "snapshots", "Snapshots"),
    (Tab::Sharing, "sharing", "Sharing"),
    (Tab::Schedules, "schedules", "Schedules"),
];

impl Tab {
    /// The selected tab, Overview without a choice, or `None` for an unknown one.
    pub(crate) fn from_query(query: Option<&str>) -> Option<Self> {
        let chosen = query
            .into_iter()
            .flat_map(|q| q.split('&'))
            .find_map(|pair| pair.strip_prefix("tab="));
        match chosen {
            None => Some(Self::Overview),
            Some(id) => TABS.iter().find(|(_, i, _)| *i == id).map(|(tab, ..)| *tab),
        }
    }

    pub(super) fn href(self, dataset: &str) -> String {
        let base = href("/datasets/", dataset);
        match TABS.iter().find(|(tab, ..)| *tab == self) {
            Some((_, id, _)) if self != Self::Overview => format!("{base}?tab={id}"),
            _ => base,
        }
    }
}

struct TabLink {
    label: &'static str,
    href: String,
    current: &'static str,
    count: Option<usize>,
}

/// One toolbar entry. An unavailable one stays visible and says why.
pub(super) struct Action {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
    pub(super) icon: Icon,
    /// Where it leads: a form of its own, or straight to the review of `fields`.
    pub(super) href: String,
    pub(super) fields: Vec<(&'static str, String)>,
    pub(super) reason: Option<String>,
}

/// The reason all of `actions` share, to say it once.
pub(super) fn shared(actions: &[Action]) -> Option<&str> {
    let first = actions.first()?.reason.as_deref()?;
    let same = |action: &Action| action.reason.as_deref() == Some(first);
    actions.iter().all(same).then_some(first)
}

struct Fact {
    name: &'static str,
    value: String,
    bytes: Option<u64>,
    source: Option<String>,
    /// The form that changes this property.
    edit: Option<String>,
    /// The dataset the value names.
    link: Option<String>,
}

fn text(name: &'static str, value: impl Into<String>) -> Fact {
    Fact {
        name,
        value: value.into(),
        bytes: None,
        source: None,
        edit: None,
        link: None,
    }
}

fn bytes(name: &'static str, value: u64) -> Fact {
    Fact {
        bytes: Some(value),
        ..text(name, iec(value))
    }
}

fn with_source(name: &'static str, property: &Property<String>) -> Fact {
    Fact {
        source: Some(source(&property.source)),
        ..text(name, &property.value)
    }
}

/// A byte property where zero means that no limit is set.
fn limit(name: &'static str, value: u64, origin: &zino_core::dataset::Source) -> Fact {
    Fact {
        value: if value == 0 {
            "none".into()
        } else {
            iec(value)
        },
        source: Some(source(origin)),
        ..bytes(name, value)
    }
}

/// How the space charged to a dataset splits up, as widths of a bar 1000 units wide.
struct Space {
    parts: Vec<Part>,
    used: String,
    available: String,
}

struct Part {
    label: &'static str,
    class: &'static str,
    value: String,
    x: u64,
    width: u64,
}

impl Space {
    fn new(dataset: &Dataset, dependencies: Option<&Dependencies>) -> Self {
        let used = dataset.used_bytes;
        let total = u128::from(used) + u128::from(dataset.available_bytes);
        let mut segments = Vec::new();
        if let Some(d) = dependencies {
            segments.extend([
                ("This dataset", "data", d.used_by_dataset),
                ("Snapshots", "snapshots", d.used_by_snapshots),
                ("Children", "children", d.used_by_children),
                ("Refreservation", "reserved", d.used_by_refreservation),
            ]);
        }
        // The inventory and the breakdown can come from different transactions.
        if segments.iter().map(|s| u128::from(s.2)).sum::<u128>() != u128::from(used) {
            segments = vec![("Used", "data", used)];
        }
        segments.push(("Available", "available", dataset.available_bytes));
        let mut x = 0;
        let parts = segments
            .into_iter()
            .filter(|(.., bytes)| *bytes > 0)
            .map(|(label, class, bytes)| {
                // Never invisible: a small share still gets a sliver.
                let share = u128::from(bytes) * 1000 / total.max(1);
                let width = u64::try_from(share).unwrap_or(1000).max(4);
                let part = Part {
                    label,
                    class,
                    value: iec(bytes),
                    x,
                    width,
                };
                x += width;
                part
            })
            .collect();
        Self {
            parts,
            used: iec(used),
            available: iec(dataset.available_bytes),
        }
    }
}

pub(super) struct SnapshotRow {
    pub(super) name: String,
    /// The part after `@`.
    pub(super) component: String,
    pub(super) href: String,
    pub(super) created: Moment,
    pub(super) age: String,
    /// What only this snapshot holds, if it is known.
    pub(super) used: Option<(u64, String)>,
    /// Empty when dependencies could not be read.
    pub(super) holds: String,
    pub(super) clones: String,
}

pub(super) struct ChildRow {
    pub(super) label: String,
    pub(super) href: String,
    pub(super) kind: &'static str,
    pub(super) used: String,
    pub(super) referenced: String,
    pub(super) state: State,
}

/// What the dataset page may offer, and why it offers nothing.
pub(crate) struct Changes {
    /// Why no form is offered, or where changes are allowed.
    pub(crate) note: String,
    pub(crate) allowed: bool,
    pub(crate) dataset: String,
    /// A grant root can lose snapshots but not its live dataset.
    pub(crate) allow_live_removal: bool,
    /// Comparison and file restore need a mounted filesystem and the helper.
    pub(crate) allow_compare: bool,
    /// Whether this OpenZFS can rewrite files.
    pub(crate) rewrite: bool,
    pub(crate) key_loaded: bool,
    pub(crate) key_locked: bool,
}

/// Readings of the selected dataset that are taken with each page.
pub(crate) struct Selection {
    pub(crate) snapshots: Result<SizedSnapshots, ReadError>,
    pub(crate) dependencies: Result<Dependencies, ReadError>,
    /// Read only for the Overview tab.
    pub(crate) settable: Option<Result<BTreeMap<String, Settable>, ReadError>>,
    /// Read only for the Sharing tab.
    pub(crate) shares: Option<Shares>,
    /// Who may use its files, read with them, unless it is not mounted.
    pub(crate) permissions: Option<Result<Vec<PermissionRow>, String>>,
    /// Whom they keep out of a share, read with them.
    pub(crate) lacking: Vec<String>,
    /// Why they cannot change, read with them.
    pub(crate) share_access: Option<Result<(), String>>,
    /// Read only for the Schedules tab.
    pub(crate) schedules: Schedules,
    pub(crate) may_schedule: bool,
    /// Work on its files that runs now.
    pub(crate) job: Option<Job>,
}

#[derive(Template)]
#[template(path = "dataset.html")]
struct DatasetPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    name: &'a str,
    kind: &'static str,
    icon: Icon,
    guid: String,
    tab: Tab,
    tabs: Vec<TabLink>,
    /// At most two buttons; the rest is in the menu.
    actions: Vec<Action>,
    more: Vec<Action>,
    /// The mount or key state, in words.
    state: State,
    space: Space,
    facts: Vec<Fact>,
    /// Whether any of them can change.
    editable: bool,
    children: Vec<ChildRow>,
    /// The work that runs on its files, by ID, and how far it is.
    job: Option<(u64, &'static str)>,
    note: Option<String>,
    properties_note: Option<String>,
    settable_note: Option<String>,
    snapshots: Result<Vec<SnapshotRow>, String>,
    dependencies_note: Option<String>,
    shares: shares::Table,
    schedules: schedules::Table,
    /// The kinds of schedule that it can have.
    add: Vec<Action>,
    permissions: Option<Result<Vec<PermissionRow>, String>>,
    changes: Changes,
}

fn kind(dataset: &Dataset) -> (&'static str, Icon) {
    match dataset.kind {
        DatasetKind::Filesystem { .. } => ("Filesystem", icon::FILESYSTEM),
        DatasetKind::Volume { .. } => ("Volume", icon::VOLUME),
    }
}

fn is_locked(dataset: &Dataset, properties: Option<&DatasetProperties>) -> bool {
    properties
        .filter(|p| p.guid == dataset.guid)
        .and_then(|p| p.key_status.as_ref())
        .is_some_and(|status| status.value == "unavailable")
}

fn state(dataset: &Dataset, properties: Option<&DatasetProperties>) -> State {
    let (text, class) = match dataset.kind {
        _ if is_locked(dataset, properties) => ("Locked", "warn"),
        DatasetKind::Filesystem { mounted: true, .. } => ("Mounted", "ok"),
        DatasetKind::Filesystem { .. } => ("Not mounted", "off"),
        DatasetKind::Volume { .. } => ("Block device", "off"),
    };
    State {
        text: text.into(),
        class,
    }
}

/// The visible actions and those in the menu.
fn actions(
    changes: &Changes,
    volume: bool,
    locked: bool,
    dependencies: Option<&Dependencies>,
) -> (Vec<Action>, Vec<Action>) {
    let name = changes.dataset.as_str();
    let action = |id, label, icon, href: String, reason: Option<String>| Action {
        id,
        label,
        icon,
        href,
        fields: Vec::new(),
        reason: if changes.allowed {
            reason
        } else {
            Some(changes.note.clone())
        },
    };
    let review =
        |id, label, icon, path: &str, fields: Vec<(&'static str, String)>, reason| Action {
            fields,
            ..action(id, label, icon, path.into(), reason)
        };
    let key = |id, label, operation: &str, reason| {
        let fields = vec![("dataset", name.into()), ("action", operation.into())];
        review(id, label, icon::LOCK, "/changes/key", fields, reason)
    };
    let parent = match (volume, locked) {
        (true, _) => Some("A volume cannot have children.".into()),
        (_, true) => Some("Load the encryption key first.".into()),
        _ => None,
    };
    let root = (!changes.allow_live_removal).then(|| {
        "This is the root of the subtree open for changes. It cannot be destroyed.".into()
    });
    let create = action(
        "create",
        "Create dataset",
        icon::PLUS,
        super::create::href(name),
        parent,
    );
    let snapshot = action(
        "snapshot",
        "Take snapshot",
        icon::CAMERA,
        super::snapshot::take_href(name),
        None,
    );
    let property = action(
        "property",
        "Change properties",
        icon::SLIDERS,
        super::property::href(name, None),
        None,
    );
    let destroy = review(
        "destroy",
        "Destroy",
        icon::TRASH,
        "/changes/destructive",
        vec![("action", "destroy_dataset".into()), ("name", name.into())],
        root,
    );
    if changes.key_locked {
        let load = key("key", "Load key", "load", None);
        return (vec![load, snapshot], vec![create, property, destroy]);
    }
    let keys = if changes.key_loaded {
        vec![
            key("key", "Unload key", "unload", None),
            key("key-change", "Change key", "change", None),
        ]
    } else {
        let reason = match dependencies.map(|d| d.encryption_root.as_deref()) {
            None => "Whether this dataset is encrypted could not be read.".into(),
            Some(None) => "This dataset is not encrypted.".into(),
            Some(Some(root)) if root == name => "The key status could not be read.".into(),
            Some(Some(root)) => format!("The key belongs to {root}. Load or unload it there."),
        };
        vec![key("key", "Unload key", "unload", Some(reason))]
    };
    let mut more = vec![property];
    if changes.rewrite && !volume {
        let mounted = (!changes.allow_compare).then(|| "Mount the filesystem first.".into());
        let fields = vec![("dataset", name.into())];
        let path = "/changes/rewrite";
        more.push(review(
            "rewrite",
            "Rewrite files",
            icon::REWRITE,
            path,
            fields,
            mounted,
        ));
    }
    more.extend(keys);
    more.push(destroy);
    if volume {
        more.insert(0, create);
        return (vec![snapshot], more);
    }
    (vec![create, snapshot], more)
}

/// Direct children in name order.
pub(super) fn children(
    datasets: &BTreeMap<String, Dataset>,
    properties: Option<&BTreeMap<String, DatasetProperties>>,
    parent: &str,
) -> Vec<ChildRow> {
    datasets
        .iter()
        .filter_map(|(name, dataset)| {
            let label = name.strip_prefix(parent)?.strip_prefix('/')?;
            (!label.contains('/')).then(|| ChildRow {
                label: label.into(),
                href: href("/datasets/", name),
                kind: kind(dataset).0,
                used: iec(dataset.used_bytes),
                referenced: iec(dataset.referenced_bytes),
                state: state(dataset, properties.and_then(|p| p.get(name))),
            })
        })
        .collect()
}

/// What the shared reading says about space, mounting and origin.
fn facts(
    name: &str,
    dataset: &Dataset,
    dependencies: Option<&Dependencies>,
    editable: bool,
) -> Vec<Fact> {
    let mut facts = match &dataset.kind {
        DatasetKind::Filesystem {
            mounted,
            mountpoint,
        } => vec![
            text("mounted", if *mounted { "yes" } else { "no" }),
            Fact {
                edit: (editable && *mounted).then(|| super::mountpoint::href(name)),
                ..with_source("mountpoint", mountpoint)
            },
        ],
        DatasetKind::Volume { size_bytes } => vec![Fact {
            source: Some(source(&size_bytes.source)),
            ..bytes("volsize", size_bytes.value)
        }],
    };
    // The bar above shows the other sizes.
    facts.push(bytes("referenced", dataset.referenced_bytes));
    let origin = dependencies.and_then(|deps| deps.origin.as_ref());
    facts.extend(origin.map(|origin| text("origin", origin)));
    facts
}

/// What a change may set, and the compression and quota of the shared reading without it.
fn settings(props: Option<&DatasetProperties>, settable: Option<&Settable>) -> Vec<Fact> {
    let mut rows = Vec::new();
    for setting in all_settings() {
        let name = setting.name();
        if let Some(property) = settable.and_then(|s| s.values.get(&setting)) {
            rows.push(match (setting, property.value.parse()) {
                (Setting::Recordsize, Ok(value)) => Fact {
                    source: Some(source(&property.source)),
                    ..bytes(name, value)
                },
                (setting, Ok(value)) if !setting.inheritable() => {
                    limit(name, value, &property.source)
                }
                _ => with_source(name, property),
            });
            continue;
        }
        let Some(props) = props else { continue };
        match setting {
            Setting::Compression => rows.push(with_source(name, &props.compression)),
            Setting::Quota => rows.extend(
                props
                    .quota_bytes
                    .as_ref()
                    .map(|quota| limit(name, quota.value, &quota.source)),
            ),
            _ => {}
        }
    }
    rows
}

fn encryption(props: Option<&DatasetProperties>, key_root: Option<&str>, name: &str) -> Vec<Fact> {
    let mut rows = Vec::new();
    if let Some(props) = props {
        rows.push(with_source("encryption", &props.encryption));
        let status = props.key_status.as_ref();
        rows.extend(status.map(|status| with_source("keystatus", status)));
    }
    rows.extend(key_root.map(|root| Fact {
        // The key is loaded and unloaded there.
        link: (root != name).then(|| href("/datasets/", root)),
        ..text("encryptionroot", root)
    }));
    rows
}

fn snapshot_rows(
    snapshots: Result<SizedSnapshots, ReadError>,
    dependencies: Option<&Dependencies>,
    now: SystemTime,
) -> Result<Vec<SnapshotRow>, String> {
    let rows = snapshots.map_err(|error| {
        format!(
            "Could not read snapshots: {}. {}",
            describe(error),
            explain(error)
        )
    })?;
    Ok(rows
        .into_iter()
        .map(|(name, (time, used))| {
            let (holds, clones) = match dependencies.map(|d| d.snapshots.get(&name)) {
                None => ("unknown".into(), "unknown".into()),
                Some(None) => ("0".into(), String::new()),
                Some(Some(s)) => (s.holds.to_string(), s.clones.join(", ")),
            };
            SnapshotRow {
                created: time.into(),
                age: ago(unix(now), unix(time)),
                used: used.map(|bytes| (bytes, iec(bytes))),
                href: super::snapshot::href(&name),
                component: name.split_once('@').map_or("", |(_, c)| c).into(),
                name,
                holds,
                clones,
            }
        })
        .collect())
}

fn crumbs(name: &str) -> Vec<Crumb> {
    let (pool, _) = name.split_once('/').unwrap_or((name, ""));
    let mut crumbs = vec![Crumb {
        label: format!("Pool {pool}"),
        href: href("/pools/", pool),
    }];
    crumbs.extend(name.match_indices('/').map(|(end, _)| Crumb {
        label: name[..end].rsplit('/').next().unwrap_or(name).into(),
        href: href("/datasets/", &name[..end]),
    }));
    crumbs
}

pub(crate) fn dataset(
    found: &Discovery,
    mut frame: Frame<'_>,
    name: &str,
    tab: Option<Tab>,
    selection: Selection,
    changes: Changes,
) -> Response {
    let stale = &found.stale;
    let datasets = reading(&found.datasets, &stale.datasets);
    let properties = reading(&found.properties, &stale.properties);
    let Some(dataset) = datasets.data.and_then(|d| d.get(name)) else {
        return match datasets.data {
            Some(_) => missing(found, frame, "Dataset", name),
            None => {
                let message = datasets.note("datasets").unwrap_or_default();
                notice(
                    found,
                    frame,
                    StatusCode::BAD_GATEWAY,
                    format!("Dataset {name}"),
                    message,
                )
            }
        };
    };
    let volume = matches!(dataset.kind, DatasetKind::Volume { .. });
    let sharing = found.servers.any() && !volume;
    let Some(tab) = tab.filter(|tab| *tab != Tab::Sharing || sharing) else {
        return notice(
            found,
            frame,
            StatusCode::NOT_FOUND,
            "Tab not found".into(),
            format!("Dataset {name} has no such tab."),
        );
    };
    let dependencies = selection.dependencies.as_ref().ok();
    let mut properties_note = properties.note("dataset properties");
    // Same name, different GUID: never attach another dataset's values.
    let other =
        "The property reading describes a different dataset with this name. Refresh to try again.";
    let props = properties.data.and_then(|p| p.get(name));
    if props.is_some_and(|p| p.guid != dataset.guid) {
        properties_note = Some(other.into());
    }
    let props = props.filter(|p| p.guid == dataset.guid);
    let (settable, settable_note) = match &selection.settable {
        None => (None, None),
        Some(Ok(all)) => match all.get(name).filter(|s| s.guid == dataset.guid) {
            Some(settable) => (Some(settable), None),
            None => (None, Some(other.into())),
        },
        Some(Err(error)) => (
            None,
            Some(format!(
                "Could not read further properties: {}. {}",
                describe(*error),
                explain(*error)
            )),
        ),
    };
    let key_root = dependencies.and_then(|d| d.encryption_root.as_deref());
    let state = state(dataset, props);
    let locked = is_locked(dataset, props);
    let mut snapshots = snapshot_rows(selection.snapshots, dependencies, found.observed_at);
    if let Ok(rows) = &mut snapshots {
        // The newest first.
        rows.sort_by(|a, b| b.created.cmp(&a.created));
    }
    let (kind, icon) = kind(dataset);
    let (actions, more) = actions(&changes, volume, locked, dependencies);
    let mut facts = facts(name, dataset, dependencies, changes.allowed);
    facts.extend(settings(props, settable).into_iter().map(|fact| {
        Fact {
            edit: (changes.allowed && settable.is_some())
                .then(|| super::property::href(name, Setting::parse(fact.name))),
            ..fact
        }
    }));
    facts.extend(encryption(props, key_root, name));
    frame.path = tab.href(name);
    frame.crumbs = crumbs(name);
    let page_data = DatasetPage {
        nav: nav(found, Some(name), true),
        name,
        kind,
        icon,
        guid: dataset.guid.to_string(),
        tab,
        tabs: TABS
            .into_iter()
            .filter(|(other, ..)| *other != Tab::Sharing || sharing)
            .map(|(other, _, label)| TabLink {
                label,
                href: other.href(name),
                current: aria(other == tab),
                count: (other == Tab::Snapshots)
                    .then(|| snapshots.as_ref().ok().map(Vec::len))
                    .flatten(),
            })
            .collect(),
        actions,
        more,
        state,
        space: Space::new(dataset, dependencies),
        editable: facts.iter().any(|fact| fact.edit.is_some()),
        facts,
        children: datasets
            .data
            .map(|all| children(all, properties.data, name))
            .unwrap_or_default(),
        job: selection
            .job
            .filter(|job| job.step != JobStep::Swapping)
            .map(|job| (job.id, at_work(&job.work.action))),
        note: datasets.note("datasets"),
        properties_note,
        settable_note,
        snapshots,
        dependencies_note: dependencies_note(&selection.dependencies),
        permissions: selection.permissions,
        add: match selection.may_schedule {
            true => schedules::add_to_dataset(&selection.schedules, name),
            false => Vec::new(),
        },
        schedules: schedules::Table::of_dataset(&selection.schedules, name, selection.may_schedule),
        shares: shares::Table::new(
            &selection.shares.unwrap_or_default(),
            shares::Around {
                dataset: Some(name),
                servers: found.servers,
                change: &selection.share_access.unwrap_or(Ok(())),
                // The access is that of this dataset.
                covers: &|_| true,
                known: found.datasets.is_ok(),
                host: frame.site.host,
            },
            selection.lacking,
        ),
        changes,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

/// The page of the snapshot `name` of the dataset `changes` is about.
pub(crate) fn snapshot(
    found: &Discovery,
    frame: Frame<'_>,
    name: &str,
    selection: Selection,
    changes: Changes,
) -> Response {
    let note = dependencies_note(&selection.dependencies);
    let known = selection.snapshots.as_ref().ok();
    let taken = known.and_then(|all| all.get(name)).map(|(taken, _)| *taken);
    let rows = snapshot_rows(
        selection.snapshots,
        selection.dependencies.as_ref().ok(),
        found.observed_at,
    );
    let rows = match rows {
        Ok(rows) => rows,
        Err(message) => {
            let heading = format!("Snapshot {name}");
            return notice(found, frame, StatusCode::BAD_GATEWAY, heading, message);
        }
    };
    let (mut this, others): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.name == name);
    match this.pop().zip(taken) {
        Some((row, taken)) => {
            // `zfs diff` compares an earlier snapshot with a later one.
            let later = others.into_iter().filter(|o| o.created >= row.created);
            let later = later.collect();
            super::snapshot::snapshot(found, frame, (row, taken), later, note, changes)
        }
        None => missing(found, frame, "Snapshot", name),
    }
}

fn dependencies_note(dependencies: &Result<Dependencies, ReadError>) -> Option<String> {
    dependencies.as_ref().err().map(|error| {
        format!(
            "Could not read clones, holds and encryption: {}. {}",
            describe(*error),
            explain(*error)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_never_shares_a_url_with_a_child_dataset() {
        assert_eq!(Tab::from_query(None), Some(Tab::Overview));
        assert_eq!(
            Tab::from_query(Some("a=b&tab=snapshots")),
            Some(Tab::Snapshots)
        );
        assert_eq!(Tab::from_query(Some("tab=other")), None);
        for (tab, ..) in TABS {
            let url = tab.href("tank/my data");
            let (path, query) = url
                .split_once('?')
                .map_or((&*url, None), |(p, q)| (p, Some(q)));
            assert_eq!(path, "/datasets/tank/my%20data");
            assert_eq!(Tab::from_query(query), Some(tab));
        }
    }
}
