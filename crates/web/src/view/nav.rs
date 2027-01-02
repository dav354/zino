//! The tree of pools and datasets.

use askama::Template;

use super::icon::Icon;
use super::{aria, href, icon, reading};
use zino_core::change::in_subtree;
use zino_core::dataset::DatasetKind;
use zino_core::discovery::{Discovery, Vdev};
use zino_core::format::iec;

/// A tree entry that renders its descendants inside itself.
#[derive(Template)]
#[template(path = "branch.html")]
pub(super) struct Branch {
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

pub(super) struct State {
    pub(super) text: String,
    pub(super) class: &'static str,
}

/// The class that colors a pool or device state; the text always accompanies it.
pub(super) fn health(state: &str) -> &'static str {
    match state {
        // A spare is ready or replaces a failed device.
        "ONLINE" | "AVAIL" | "INUSE" => "ok",
        "DEGRADED" => "warn",
        "OFFLINE" | "REMOVED" => "off",
        _ => "bad",
    }
}

/// Use the recorded name, not a new disk lookup for every page.
pub(super) fn disk_links(found: &Discovery) -> Vec<(String, String)> {
    fn collect(pool: &str, vdev: &Vdev, links: &mut Vec<(String, String)>) {
        if vdev.vdev_type == "disk" {
            links.push((
                format!("{pool} · {}", vdev.name),
                super::disk::disk_href(pool, vdev.guid),
            ));
        }
        for child in vdev.vdevs.values() {
            collect(pool, child, links);
        }
    }
    let mut links = Vec::new();
    if let Ok(topology) = &found.status {
        for (pool, root) in &topology.pools {
            collect(pool, root, &mut links);
        }
    }
    links
}

/// Pools, then their child datasets in component order (not byte order).
/// `swap` allows in-place navigation, which only dataset pages support so far.
pub(super) fn nav(found: &Discovery, selected: Option<&str>, swap: bool) -> Vec<Branch> {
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
