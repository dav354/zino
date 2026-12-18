//! Server-rendered pages shared by `serve` and `demo`. The URL holds the selection.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use crate::PoolSummary;
use crate::dataset::{DatasetKind, Property, Source};
use crate::discovery::{Discovery, Kept, Observation, Vdev};
use crate::web::{iec, page, rfc3339};
use crate::zpool::ReadError;

/// Header and refresh line. `user` is `None` only in the demo.
pub(crate) struct Frame<'a> {
    user: Option<&'a str>,
    observed: Option<String>,
    path: String,
    title: String,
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
        Some(format!(
            "Could not read {what}: {}. {} {tail}",
            describe(error),
            explain(error)
        ))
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

pub(crate) fn describe(error: ReadError) -> String {
    serde_json::to_value(error)
        .ok()
        .and_then(|v| v.as_str().map(|s| s.replace('_', " ")))
        .unwrap_or_else(|| "unknown error".into())
}

/// What an operator can do about each failure. Never includes raw command output.
fn explain(error: ReadError) -> &'static str {
    match error {
        ReadError::Denied => {
            "The account running zfsui cannot open /dev/zfs. zfsui never retries as root."
        }
        ReadError::Unavailable => "The OpenZFS tool or its output is not available on this host.",
        ReadError::UnsupportedOption => {
            "This OpenZFS release does not offer JSON output for the query."
        }
        ReadError::UnsupportedVersion => {
            "The JSON output version is not one zfsui has been tested with."
        }
        ReadError::TimedOut => "The query took longer than 10 seconds and was stopped.",
        ReadError::Truncated => "The output exceeded the 4 MiB limit.",
        ReadError::InvalidOutput => "The output could not be decoded.",
        ReadError::InconsistentIdentity => {
            "The readings disagreed on names or GUIDs, probably because of a concurrent change. Refresh to try again."
        }
        ReadError::UnconfirmedEmpty => "An empty pool list could not be confirmed.",
        ReadError::CommandFailed => "The query failed.",
    }
}

/// Percent-encode a dataset name for a path, keeping `/` as a separator.
fn href(prefix: &str, name: &str) -> String {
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

fn source(source: &Source) -> String {
    match source {
        Source::Local => "Local".into(),
        Source::Inherited(from) => format!("Inherited from {from}"),
        Source::Default => "Default".into(),
        Source::Received => "Received".into(),
        Source::Temporary => "Temporary".into(),
        Source::None => "\u{2014}".into(),
        Source::Other(kind) => kind.to_lowercase(),
    }
}

fn aria(current: bool) -> &'static str {
    if current { "page" } else { "false" }
}

struct NavItem {
    label: String,
    href: String,
    depth: usize,
    /// `aria-current` value: "page" or "false".
    current: &'static str,
}

/// Pools, then their child datasets in component order (not byte order).
fn nav(found: &Discovery, selected: Option<&str>) -> Vec<NavItem> {
    let pools = reading(&found.pools, &found.stale.pools);
    let datasets = reading(&found.datasets, &found.stale.datasets);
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
    let mut children: Vec<&str> = datasets
        .data
        .into_iter()
        .flat_map(|d| d.keys())
        .filter(|n| n.contains('/'))
        .map(String::as_str)
        .collect();
    children.sort_by(|a, b| a.split('/').cmp(b.split('/')));
    let mut items = Vec::new();
    for pool in names {
        items.push(NavItem {
            label: pool.into(),
            href: href("/pools/", pool),
            depth: 0,
            current: aria(selected == Some(pool)),
        });
        for name in children
            .iter()
            .filter(|n| n.split('/').next() == Some(pool))
        {
            items.push(NavItem {
                label: name.rsplit('/').next().unwrap_or(name).into(),
                href: href("/datasets/", name),
                depth: name.matches('/').count(),
                current: aria(selected == Some(*name)),
            });
        }
    }
    items
}

impl<'a> Frame<'a> {
    pub(crate) fn new(
        found: &Discovery,
        user: Option<&'a str>,
        path: String,
        title: String,
    ) -> Self {
        let observed = match found.observation {
            Observation::Live(time) => Some(rfc3339(time)),
            Observation::Demo => None,
        };
        Self {
            user,
            observed,
            path,
            title,
        }
    }

    fn current(&self) -> &'static str {
        aria(self.path == "/")
    }
}

struct Check {
    label: &'static str,
    state: &'static str,
    text: String,
}

pub(crate) struct Row {
    name: String,
    href: String,
    guid: String,
    health: String,
    healthy: bool,
    size_bytes: u64,
    allocated_bytes: u64,
    free_bytes: u64,
    size: String,
    allocated: String,
    free: String,
}

impl From<&PoolSummary> for Row {
    fn from(pool: &PoolSummary) -> Self {
        Self {
            name: pool.name.clone(),
            href: href("/pools/", &pool.name),
            guid: pool.guid.to_string(),
            health: pool.health.clone(),
            healthy: pool.health == "ONLINE",
            size: iec(pool.size_bytes),
            allocated: iec(pool.allocated_bytes),
            free: iec(pool.free_bytes),
            size_bytes: pool.size_bytes,
            allocated_bytes: pool.allocated_bytes,
            free_bytes: pool.free_bytes,
        }
    }
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct Dashboard<'a> {
    frame: Frame<'a>,
    nav: Vec<NavItem>,
    rows: Vec<Row>,
    note: Option<String>,
    stale: bool,
    checks: Vec<Check>,
}

pub(crate) fn dashboard(found: &Discovery, frame: Frame<'_>) -> Response {
    let stale = &found.stale;
    let pools = reading(&found.pools, &stale.pools);
    let userland = reading(&found.versions.userland, &stale.userland);
    let module = reading(&found.versions.module, &stale.module);
    let mut checks = vec![
        userland.check("OpenZFS tools", userland.data.cloned().unwrap_or_default()),
        module.check("Kernel module", module.data.cloned().unwrap_or_default()),
    ];
    if found.versions.mismatch() == Some(true) {
        checks.push(Check {
            label: "Version match",
            state: "warning",
            text: "The tools and the loaded kernel module report different releases.".into(),
        });
    }
    let available = || "Available".to_string();
    checks.extend([
        pools.check("Pool list", available()),
        reading(&found.status, &stale.status).check("Pool topology", available()),
        reading(&found.features, &stale.features).check("Pool features", available()),
        reading(&found.datasets, &stale.datasets).check("Datasets", available()),
        reading(&found.properties, &stale.properties).check("Dataset properties", available()),
    ]);
    let page_data = Dashboard {
        nav: nav(found, None),
        rows: pools.data.into_iter().flatten().map(Row::from).collect(),
        note: pools.note("pools"),
        stale: pools.since.is_some(),
        checks,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

struct VdevRow {
    name: String,
    kind: String,
    state: String,
    healthy: bool,
    depth: usize,
}

fn flatten(vdev: &Vdev, depth: usize, rows: &mut Vec<VdevRow>) {
    rows.push(VdevRow {
        name: vdev.name.clone(),
        kind: vdev.vdev_type.clone(),
        state: vdev.state.clone(),
        healthy: vdev.state == "ONLINE",
        depth,
    });
    for child in vdev.vdevs.values() {
        flatten(child, depth + 1, rows);
    }
}

#[derive(Template)]
#[template(path = "pool.html")]
struct PoolPage<'a> {
    frame: Frame<'a>,
    nav: Vec<NavItem>,
    name: &'a str,
    summary: Option<Row>,
    summary_note: Option<String>,
    vdevs: Vec<VdevRow>,
    topology_note: Option<String>,
    compatibility: Option<String>,
    imported_readonly: Option<String>,
    flags: Vec<(String, String)>,
    features_note: Option<String>,
    root_dataset: Option<String>,
}

#[derive(Template)]
#[template(path = "notice.html")]
struct Notice<'a> {
    frame: Frame<'a>,
    nav: Vec<NavItem>,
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
    let nav = nav(found, None);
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
        "{kind} {name} is not in the current reading. It may have been destroyed, renamed or exported outside zfsui. No other {} was selected in its place.",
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

pub(crate) fn pool(found: &Discovery, frame: Frame<'_>, name: &str) -> Response {
    let stale = &found.stale;
    let pools = reading(&found.pools, &stale.pools);
    let topology = reading(&found.status, &stale.status);
    let features = reading(&found.features, &stale.features);
    let datasets = reading(&found.datasets, &stale.datasets);
    let summary = pools.data.and_then(|p| p.iter().find(|p| p.name == name));
    let mut root = topology.data.and_then(|t| t.get(name));
    let mut topology_note = topology.note("the pool topology");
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
    let mut vdevs = Vec::new();
    if let Some(root) = root {
        for child in root.vdevs.values() {
            flatten(child, 0, &mut vdevs);
        }
    }
    let pool_features = features
        .data
        .and_then(|f| f.get(&guid))
        .filter(|f| f.name == name);
    let root_dataset = datasets
        .data
        .filter(|d| d.contains_key(name))
        .map(|_| href("/datasets/", name));
    let page_data = PoolPage {
        nav: nav(found, Some(name)),
        name,
        summary: summary.map(Row::from),
        summary_note: pools.note("pools"),
        vdevs,
        topology_note,
        compatibility: pool_features.and_then(|f| f.compatibility.clone()),
        imported_readonly: pool_features.and_then(|f| f.readonly.clone()),
        flags: pool_features
            .map(|f| f.flags.clone().into_iter().collect())
            .unwrap_or_default(),
        features_note: features.note("pool features"),
        root_dataset,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

struct Fact {
    name: &'static str,
    value: String,
    bytes: Option<u64>,
    source: Option<String>,
}

fn bytes(name: &'static str, value: u64) -> Fact {
    Fact {
        name,
        value: iec(value),
        bytes: Some(value),
        source: None,
    }
}

fn with_source(name: &'static str, property: &Property<String>) -> Fact {
    Fact {
        name,
        value: property.value.clone(),
        bytes: None,
        source: Some(source(&property.source)),
    }
}

#[derive(Template)]
#[template(path = "dataset.html")]
struct DatasetPage<'a> {
    frame: Frame<'a>,
    nav: Vec<NavItem>,
    name: &'a str,
    pool: &'a str,
    pool_href: String,
    kind: &'static str,
    guid: String,
    facts: Vec<Fact>,
    properties: Vec<Fact>,
    note: Option<String>,
    properties_note: Option<String>,
}

pub(crate) fn dataset(found: &Discovery, frame: Frame<'_>, name: &str) -> Response {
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
    let (kind, mut facts) = match &dataset.kind {
        DatasetKind::Filesystem {
            mounted,
            mountpoint,
        } => (
            "Filesystem",
            vec![
                Fact {
                    name: "mounted",
                    value: if *mounted { "yes" } else { "no" }.into(),
                    bytes: None,
                    source: None,
                },
                with_source("mountpoint", mountpoint),
            ],
        ),
        DatasetKind::Volume { size_bytes } => (
            "Volume",
            vec![Fact {
                source: Some(source(&size_bytes.source)),
                ..bytes("volsize", size_bytes.value)
            }],
        ),
    };
    facts.extend([
        bytes("used", dataset.used_bytes),
        bytes("available", dataset.available_bytes),
        bytes("referenced", dataset.referenced_bytes),
    ]);
    let mut properties_note = properties.note("dataset properties");
    let mut rows = Vec::new();
    match properties.data.and_then(|p| p.get(name)) {
        // Same name, different GUID: never attach another dataset's values.
        Some(props) if props.guid != dataset.guid => {
            properties_note = Some("The property reading describes a different dataset with this name. Refresh to try again.".into());
        }
        Some(props) => {
            rows.push(with_source("compression", &props.compression));
            if let Some(quota) = &props.quota_bytes {
                let value = if quota.value == 0 {
                    "none".into()
                } else {
                    iec(quota.value)
                };
                rows.push(Fact {
                    name: "quota",
                    value,
                    bytes: Some(quota.value),
                    source: Some(source(&quota.source)),
                });
            }
            rows.push(with_source("encryption", &props.encryption));
            if let Some(status) = &props.key_status {
                rows.push(with_source("keystatus", status));
            }
        }
        None => {}
    }
    let pool = name.split('/').next().unwrap_or(name);
    let page_data = DatasetPage {
        nav: nav(found, Some(name)),
        name,
        pool,
        pool_href: href("/pools/", pool),
        kind,
        guid: dataset.guid.to_string(),
        facts,
        properties: rows,
        note: datasets.note("datasets"),
        properties_note,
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
