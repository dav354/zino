//! The pages of the explorer.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Uri};
use axum::response::Response;

use super::{App, Verifier, datasets, shape, sign_in, token, unauthenticated};
use crate::messages::problem;
use crate::preview;
use crate::view::dataset::Tab;
use crate::view::{self, Frame};
use crate::workflow;
use zino_core::dataset::snapshot_space;
use zino_core::query::{Query, Runner, read_history};
use zino_system::host::About;

/// Which page a request selected. The name is only a lookup key, never an argument.
enum Target {
    Dashboard,
    Settings,
    Shares,
    Accounts,
    Pool(String),
    /// A pool and the GUID of one of its disks.
    Disk(String, String),
    Dataset(String),
    /// A full snapshot name.
    Snapshot(String),
}

async fn live_page<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    headers: &HeaderMap,
    uri: &Uri,
    target: Target,
) -> Response {
    if !app.signed_in(headers) {
        return sign_in(headers);
    }
    let found = app.read().await;
    let panel = app.panel().await;
    let site = app.site(shape(headers));
    let frame = |title| Frame::new(&found, site, uri.path().into(), title, panel);
    match target {
        Target::Dashboard => {
            // Only the members of a pool in trouble are named.
            let pools = found.status.iter().flat_map(|t| t.pools.values());
            let troubled = pools.filter(|root| root.state != "ONLINE");
            let disks = app.disks(troubled.flat_map(view::pool::paths).collect());
            let heat = app.heat(found.status.iter().flat_map(|t| &t.pools));
            let frame = frame("Pools".into());
            view::dashboard(
                &found,
                frame,
                &app.hub.facts(),
                &disks.await,
                &heat,
                About::read(),
            )
        }
        Target::Settings => view::settings::settings(&found, frame("Settings".into())),
        Target::Shares => {
            let shares = app.shares(&found).await;
            let access = app.share_note(None).await;
            view::shares::shares(&found, frame("Shares".into()), &shares, &access)
        }
        Target::Accounts => app.accounts(&found, frame("Accounts".into())).await,
        Target::Pool(name) => {
            let controls = app.controls(&found, &name);
            let root = found.status.as_ref().ok().and_then(|t| t.pools.get(&name));
            let paths = root.map(view::pool::paths).unwrap_or_default();
            let disks = app.disks(paths).await;
            let facts = app.hub.facts();
            let heat = app.heat(root.map(|root| (&name, root)).into_iter());
            view::pool::pool(
                &found,
                frame(name.clone()),
                &name,
                &controls,
                &disks,
                &heat,
                facts.get(&name),
            )
        }
        Target::Disk(pool, guid) => {
            let status = found.status.as_ref().ok();
            let root = status.and_then(|t| t.pools.get(&pool));
            let member = root.and_then(|root| root.member(&guid));
            // Its name depends on the other disks of the pool.
            let paths = member.and(root).map(view::pool::paths).unwrap_or_default();
            let disks = app.disks(paths).await;
            let smart = match (member, member.and_then(|disk| disk.open_path())) {
                (Some(member), Some(_)) => {
                    let smart = workflow::disk::smart(app.socket(), &pool, member.guid).await;
                    if let Ok(smart) = &smart {
                        app.temperatures.keep(member.guid, smart);
                    }
                    smart.map_err(|access| problem::no_smart(&access))
                }
                _ => Err("ZFS does not use this disk now, so Zino does not read it.".into()),
            };
            view::disk::disk(&found, frame("Disk".into()), &pool, &guid, &disks, smart)
        }
        Target::Dataset(name) => {
            let mut selection = app.selection(&found, &name).await;
            let access = app.access_note(&name).await;
            let dependencies = selection.dependencies.as_ref().ok();
            let changes = datasets::changes(&found, &name, dependencies, access);
            let tab = Tab::from_query(uri.query());
            // An unknown name costs no further reading.
            let known = found
                .datasets
                .as_ref()
                .is_ok_and(|all| all.contains_key(&name));
            if known && matches!(tab, Some(Tab::Overview)) {
                let query = Query::SettableOf(name.clone());
                selection.settable = Some(preview::readable(&app.runner, query, &name).await);
            }
            if known && matches!(tab, Some(Tab::Snapshots)) {
                let run = app.runner.run(Query::SnapshotSpace(name.clone())).await;
                // Without it the column says unknown.
                selection.space = snapshot_space(run.capture(), &name).unwrap_or_default();
            }
            if known && matches!(tab, Some(Tab::Sharing)) {
                selection.shares = Some(app.shares(&found).await);
                selection.share_access = Some(app.share_note(Some(&name)).await);
                selection.permissions = app.permissions(&found, &name).await;
            }
            selection.job = app.job(&name);
            view::dataset::dataset(&found, frame(name.clone()), &name, tab, selection, changes)
        }
        Target::Snapshot(name) => {
            let dataset = name.split('@').next().unwrap_or_default();
            let selection = app.selection(&found, dataset).await;
            let access = app.access_note(dataset).await;
            let dependencies = selection.dependencies.as_ref().ok();
            let changes = datasets::changes(&found, dataset, dependencies, access);
            view::dataset::snapshot(&found, frame(name.clone()), &name, selection, changes)
        }
    }
}

pub(super) async fn dashboard<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    live_page(&app, &headers, &uri, Target::Dashboard).await
}

pub(super) async fn settings_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    live_page(&app, &headers, &uri, Target::Settings).await
}

pub(super) async fn shares_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    live_page(&app, &headers, &uri, Target::Shares).await
}

pub(super) async fn accounts_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    live_page(&app, &headers, &uri, Target::Accounts).await
}

pub(super) async fn pool_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    Path(name): Path<String>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Pool(name)).await
}

pub(super) async fn disk_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    Path((pool, guid)): Path<(String, String)>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Disk(pool, guid)).await
}

pub(super) async fn dataset_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    Path(name): Path<String>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Dataset(name)).await
}

pub(super) async fn snapshot_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    Path(name): Path<String>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Snapshot(name)).await
}

pub(super) async fn history_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !app.signed_in(&headers) {
        return sign_in(&headers);
    }
    let found = app.read().await;
    let panel = app.panel().await;
    let entries = read_history(&app.runner).await;
    let site = app.site(shape(&headers));
    let frame = Frame::new(&found, site, uri.path().into(), "History".into(), panel);
    view::history(&found, frame, &entries)
}

/// The task list for a page that follows the event stream, so like it no activity (ADR 0018).
pub(super) async fn tasks<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if !token(&headers, app.port).is_some_and(|token| app.session_valid(token)) {
        return unauthenticated();
    }
    view::panel::tasks(app.panel().await)
}
