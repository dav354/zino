//! The pages of the explorer.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Uri};
use axum::response::Response;
use futures_util::future;
use serde::Deserialize;

use super::shares::samba::lacking;
use super::{App, ValidForm, Verifier, Visit, datasets, shape, sign_in, unauthenticated};
use crate::locked;
use crate::messages::problem;
use crate::preview;
use crate::view::attention::{Beside, List};
use crate::view::dataset::Tab;
use crate::view::panel::NEWEST;
use crate::view::{self, Frame};
use crate::workflow;
use zino_core::parameter::{self, change::Changes};
use zino_core::query::{Query, Runner};
use zino_core::schedule::Schedules;
use zino_core::upgrade;
use zino_system::host::About;

/// Which page a request selected. The name is only a lookup key, never an argument.
enum Target {
    Dashboard,
    Shares,
    Accounts,
    Schedules,
    /// What to search for in the parameters.
    Host(String),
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
    let Some(visit) = app.visit(headers) else {
        return sign_in(headers);
    };
    let (found, panel) = app.around(&visit).await;
    let site = app.site(&visit);
    let frame = |title| Frame::new(&found, site, uri.path().into(), title, panel);
    match target {
        Target::Dashboard => {
            let heat = app.heat(found.status.iter().flat_map(|t| &t.pools));
            // Only the members of a pool in trouble are named.
            let pools = found.status.iter().flat_map(|t| t.pools.values());
            let troubled = pools.filter(|root| root.state != "ONLINE" || heat.names(root));
            let disks = app.disks(troubled.flat_map(view::pool::paths).collect());
            let (disks, sources) = future::join(disks, app.sources(&found)).await;
            let facts = app.hub.facts();
            let seen = app.seen();
            let beside = Beside {
                seen: &seen,
                sources: sources.as_ref(),
                missing: app.missing(found.pools.as_deref().ok()),
            };
            let list = List::new(&found, &facts, &disks, &heat, &beside);
            let mut frame = frame("Pools".into());
            // Until the other sources answer, the last count says more.
            if sources.is_some() {
                frame.panel.attention = app.attended(&list);
            }
            let may_judge = visit.may_change().is_ok();
            view::dashboard(&found, frame, list, &heat, may_judge, About::read())
        }
        Target::Shares => {
            let shares = app.shares(&found).await;
            let access = app.share_note(&visit, None).await;
            let covers = app.shareable().await;
            let missing = app.missing(found.pools.as_deref().ok());
            view::shares::shares(
                &found,
                frame("Shares".into()),
                &shares,
                &access,
                &covers,
                &missing,
            )
        }
        Target::Schedules => {
            let schedules = app.schedules(&found).await;
            // For the results in the logs of the disks, which the next view then has.
            let tested = |pool: &String| schedules.tested.contains_key(pool);
            let pools = found.status.iter().flat_map(|t| &t.pools);
            app.heat(pools.filter(|(pool, _)| tested(pool)));
            let may_change = visit.may_change().is_ok() && app.socket().is_some();
            let facts = app.hub.facts();
            let frame = frame("Schedules".into());
            view::schedules::schedules(&found, frame, &schedules, &facts, may_change)
        }
        Target::Host(search) => {
            let module = parameter::observe(&app.runner).await;
            let change = app.parameter_note(&visit, &module).await;
            let known = app.settings().read(visit.name()).await;
            let starring = app.socket().is_some() && known.person.is_ok();
            let draft = match visit.may_change() {
                Ok(()) => app.parameters.wanted(),
                Err(_) => Changes::new(),
            };
            view::host::host(
                &found,
                frame("Host".into()),
                &module,
                &search,
                &draft,
                change,
                (&known.settings.favorites.0, starring),
            )
        }
        Target::Accounts => app.accounts(&visit, &found, frame("Accounts".into())).await,
        Target::Pool(name) => {
            let controls = app.controls(&visit, &found, &name);
            let root = found.status.as_ref().ok().and_then(|t| t.pools.get(&name));
            let paths = root.map(view::pool::paths).unwrap_or_default();
            let disks = app.disks(paths).await;
            let listed = found.pools.iter().flatten().any(|pool| pool.name == name);
            // No command runs for a pool that is not there.
            let schedules = match listed || root.is_some() {
                true => app.schedules(&found).await,
                false => Schedules::default(),
            };
            let features = match listed {
                true => app.runner.features().await,
                false => upgrade::Host::default(),
            };
            // The schedules wait for them.
            let facts = app.hub.facts();
            let heat = app.heat(root.map(|root| (&name, root)).into_iter());
            view::pool::pool(
                &found,
                frame(name.clone()),
                &name,
                &controls,
                &view::pool::Known {
                    disks: &disks,
                    seen: &app.seen(),
                    heat: &heat,
                    facts: facts.get(&name),
                    schedules: &schedules,
                    features: &features,
                    may_change: visit.may_change().is_ok() && app.socket().is_some(),
                },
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
                    smart.map_err(|access| problem::no_smart(&access, app.start()))
                }
                _ => Err("ZFS does not use this disk now, so Zino does not read it.".into()),
            };
            view::disk::disk(
                &found,
                frame("Disk".into()),
                &pool,
                &guid,
                (&disks, &app.seen()),
                smart,
            )
        }
        Target::Dataset(name) => {
            let mut selection = app.selection(&found, &name).await;
            let access = app.access_note(&visit, &name).await;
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
            if known && matches!(tab, Some(Tab::Sharing)) {
                let shares = app.shares(&found).await;
                selection.lacking = lacking(app, &shares, &name).await;
                selection.shares = Some(shares);
                selection.share_access = Some(app.share_note(&visit, Some(&name)).await);
                selection.permissions = app.permissions(&found, &name).await;
            }
            if known && matches!(tab, Some(Tab::Schedules)) {
                selection.schedules = app.schedules(&found).await;
                selection.may_schedule = visit.may_change().is_ok() && app.socket().is_some();
            }
            selection.job = app.job(&name).filter(|_| visit.may_change().is_ok());
            view::dataset::dataset(&found, frame(name.clone()), &name, tab, selection, changes)
        }
        Target::Snapshot(name) => {
            let dataset = name.split('@').next().unwrap_or_default();
            let selection = app.selection(&found, dataset).await;
            let access = app.access_note(&visit, dataset).await;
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

pub(super) async fn schedules_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    live_page(&app, &headers, &uri, Target::Schedules).await
}

#[derive(serde::Deserialize)]
pub(super) struct Search {
    #[serde(default)]
    search: String,
}

pub(super) async fn host_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    ValidForm(Search { search }): ValidForm<Search>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Host(search)).await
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
    let Some(visit) = app.visit(&headers) else {
        return sign_in(&headers);
    };
    let (found, panel) = app.around(&visit).await;
    let journal = app.journal().await;
    let list = app.last_panel(&visit);
    let site = app.site(&visit);
    let frame = Frame::new(&found, site, uri.path().into(), "History".into(), panel);
    view::history(&found, frame, list, &journal)
}

/// Which events of the journal belong into the task list.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Events {
    /// Those of a new reading.
    Read,
    /// Those that the page got before.
    Last,
}

#[derive(Deserialize)]
pub(super) struct TasksQuery {
    events: Option<Events>,
}

/// The task list for a page that follows the event stream, so like it no activity (ADR 0018).
pub(super) async fn tasks<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    ValidForm(query): ValidForm<TasksQuery>,
) -> Response {
    let Some(person) = app.token(&headers).and_then(|token| app.session(token)) else {
        return unauthenticated();
    };
    let visit = Visit {
        person,
        shape: shape(&headers),
    };
    let journal = match query.events {
        None => None,
        Some(Events::Read) => Some(app.journal().await),
        Some(Events::Last) => locked(&app.journal).clone(),
    };
    let panel = app.panel(&visit).await;
    view::panel::tasks(match journal {
        Some(journal) => panel.with(&journal, NEWEST),
        None => panel,
    })
}
