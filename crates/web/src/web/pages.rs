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
use zino_core::query::{Query, Runner, read_history};

/// Which page a request selected. The name is only a lookup key, never an argument.
enum Target {
    Dashboard,
    Settings,
    Pool(String),
    /// A pool and the GUID of one of its disks.
    Disk(String, String),
    Dataset(String),
    /// A full snapshot name.
    Snapshot(String),
}

async fn live_page<R: Runner, V: Verifier>(
    app: &App<R, V>,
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
        Target::Dashboard => view::dashboard(&found, frame("Pools".into()), &app.hub.facts()),
        Target::Settings => view::settings::settings(&found, frame("Settings".into())),
        Target::Pool(name) => {
            let maintenance = app
                .writes
                .get()
                .and_then(|_| app.maintenance(&found, &name));
            let root = found.status.as_ref().ok().and_then(|t| t.pools.get(&name));
            let paths = root.map(view::pool::paths).unwrap_or_default();
            let disks = app.disks(paths).await;
            let facts = app.hub.facts_of(&name);
            view::pool::pool(
                &found,
                frame(name.clone()),
                &name,
                maintenance,
                &disks,
                &facts,
            )
        }
        Target::Disk(pool, guid) => {
            let status = found.status.as_ref().ok();
            let member = status.and_then(|t| t.pools.get(&pool)?.member(&guid));
            let path = member.and_then(|disk| disk.open_path()).map(str::to_owned);
            let mut disks = app.disks(path.clone().into_iter().collect()).await;
            let disk = path.as_ref().and_then(|path| disks.remove(path));
            let smart = match (member, &path) {
                (Some(member), Some(_)) => crate::workflow::disk::smart(
                    app.writes.get().map(|socket| socket.as_path()),
                    &pool,
                    member.guid,
                )
                .await
                .map_err(|access| problem::no_smart(&access)),
                _ => Err("ZFS does not use this disk now, so Zino does not read it.".into()),
            };
            view::disk::disk(
                &found,
                frame("Disk".into()),
                &pool,
                &guid,
                disk.as_ref(),
                smart,
            )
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
