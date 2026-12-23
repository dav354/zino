//! The demo router: synthetic data only, no account, session or host reader.
//!
//! Changes are simulated: the usual planning code reads [`Storage`], and Apply
//! changes only that memory. There is no helper socket to send a plan to.

use std::collections::VecDeque;
use std::path::Path as FilePath;
use std::sync::Arc;

use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::datasets::changes;
use super::datasets::destructive::DestructiveForm;
use super::datasets::forms::{CloneForm, CreateInput, PropertyForm, SnapshotForm, show_create};
use super::datasets::keys::KeyForm;
use super::datasets::review::{ApplyForm, applying, done, prepare, reviewed};
use super::stream::{Follow, follow, latest, sse, unknown_range};
use super::{ValidForm, assets, guarded, inventory, problem_status, refused, shape};
use crate::change::in_subtree;
use crate::dataset;
use crate::demo::{
    self,
    storage::{GRANT, Storage},
};
use crate::discovery::Discovery;
use crate::helper::Grant;
use crate::host::{Query, Runner};
use crate::live;
use crate::messages::Kind;
use crate::metrics::{Range, unix_now};
use crate::preview::{self, Refusal, Work};
use crate::view::dataset::{Selection, Tab};
use crate::view::{self, Frame, Outcome, Panel, Shape, Site};
use crate::workflow::datasets::{self as flow, Pending};
use crate::workflow::plans::{Plans, Taken};
use crate::workflow::{Change, Problem};

/// Every visitor of one demo process shares its data, so plans need no session.
const SESSION: &str = "demo";

/// The state of one demo process. It starts over with each start.
struct Demo {
    storage: Storage,
    plans: Plans<Pending>,
}

/// The demo router has no account, session store, verifier or host reader.
pub fn demo_router(port: u16) -> Router {
    let state = Arc::new(Demo {
        storage: Storage::default(),
        plans: Plans::new(),
    });
    let routes = Router::new()
        .route("/", get(demo_dashboard))
        .route("/settings", get(demo_settings))
        .route("/pools/{name}", get(demo_pool))
        .route("/datasets/{*name}", get(demo_dataset))
        .route("/changes/create", get(create_form).post(create))
        .route("/changes/snapshot", post(snapshot))
        .route("/changes/property", post(property))
        .route("/changes/clone", post(clone))
        .route("/changes/key", post(key))
        .route("/changes/destructive", post(destructive))
        .route("/changes/apply", post(apply))
        .route("/api/v1/pools", get(demo_api_pools))
        .route("/api/v1/inventory", get(demo_api_inventory))
        .route("/history", get(demo_history))
        .route("/api/v1/tasks", get(demo_api_tasks))
        .route("/api/v1/events", get(demo_events))
        .route("/api/v1/history", get(demo_api_history))
        .route("/api/v1/metrics", get(demo_metrics))
        .route("/api/v1/metrics/history/{range}", get(demo_metric_history))
        .merge(assets::routes())
        .with_state(state);
    guarded(routes, port)
}

fn demo_frame<'a>(found: &Discovery, headers: &HeaderMap, uri: &Uri, title: &str) -> Frame<'a> {
    frame(found, shape(headers), uri.path(), title)
}

fn frame<'a>(found: &Discovery, shape: Shape, path: &str, title: &str) -> Frame<'a> {
    let site = Site {
        host: "example-nas",
        user: None,
        shape,
    };
    let panel = Panel::new(&demo::tasks(), None, false, false);
    Frame::new(found, site, path.into(), title.into(), panel)
}

/// The fixed subtree in which changes are simulated, as the helper's grant would name it.
fn grant() -> Grant {
    Grant {
        name: GRANT.into(),
        pool_guid: String::new(),
        guid: String::new(),
    }
}

async fn demo_dashboard(State(demo): State<Arc<Demo>>, headers: HeaderMap, uri: Uri) -> Response {
    let found = demo::discovery(&demo.storage);
    view::dashboard(&found, demo_frame(&found, &headers, &uri, "Pools"))
}

async fn demo_settings(State(demo): State<Arc<Demo>>, headers: HeaderMap, uri: Uri) -> Response {
    let found = demo::discovery(&demo.storage);
    view::settings::settings(&found, demo_frame(&found, &headers, &uri, "Settings"))
}

async fn demo_pool(
    State(demo): State<Arc<Demo>>,
    headers: HeaderMap,
    uri: Uri,
    Path(name): Path<String>,
) -> Response {
    let found = demo::discovery(&demo.storage);
    let frame = demo_frame(&found, &headers, &uri, &name);
    view::pool(&found, frame, &name, None)
}

async fn demo_dataset(
    State(demo): State<Arc<Demo>>,
    headers: HeaderMap,
    uri: Uri,
    Path(name): Path<String>,
) -> Response {
    let storage = &demo.storage;
    let found = demo::discovery(storage);
    let snapshots = dataset::observe_snapshots(storage, &found.datasets, &name).await;
    let dependencies = dataset::observe_dependencies(storage, &found.datasets, &name).await;
    let access = if in_subtree(&name, GRANT) {
        Ok(grant())
    } else {
        Err(format!(
            "The demo simulates changes only in {GRANT} and its descendants."
        ))
    };
    let mut changes = changes(&found, &name, dependencies.as_ref().ok(), access);
    if changes.allowed {
        changes.note = format!("Changes in {GRANT} are simulated in memory. No host command runs.");
    }
    // There are no files to compare or restore.
    changes.allow_compare = false;
    let tab = Tab::from_query(uri.query());
    let settable = match tab {
        Some(Tab::Properties) => Some(dataset::settable(
            storage.run(Query::Settable).await.capture(),
        )),
        _ => None,
    };
    let selection = Selection {
        snapshots,
        dependencies,
        settable,
    };
    let frame = demo_frame(&found, &headers, &uri, &name);
    view::dataset::dataset(&found, frame, &name, tab, selection, changes)
}

async fn demo_history(State(demo): State<Arc<Demo>>, headers: HeaderMap, uri: Uri) -> Response {
    let found = demo::discovery(&demo.storage);
    let frame = demo_frame(&found, &headers, &uri, "History");
    view::history(&found, frame, &Ok(demo::history()))
}

impl Demo {
    fn outcome(&self, shape: Shape, status: StatusCode, outcome: Outcome) -> Response {
        let found = demo::discovery(&self.storage);
        let frame = frame(&found, shape, "/", &outcome.heading);
        view::outcome(&found, frame, status, outcome)
    }

    fn refuse(&self, shape: Shape, outcome: Outcome, problem: &Problem, kind: Kind) -> Response {
        let target = outcome.dataset.clone().unwrap_or_default();
        let outcome = refused(outcome, problem, kind, &target);
        self.outcome(shape, problem_status(problem), outcome)
    }

    /// Review a plan as `serve` does, with the fixed subtree in place of the helper's grant.
    async fn review(
        &self,
        shape: Shape,
        dataset: &str,
        planned: Result<Work, Refusal>,
        notice: Option<Problem>,
    ) -> Response {
        let (work, preview) = match prepare(&self.storage, planned).await {
            Ok(prepared) => prepared,
            Err(refusal) => {
                let outcome = Outcome::dataset(dataset, refusal.heading.clone());
                return self.refuse(shape, outcome, &Problem::Planning(refusal), Kind::Dataset);
            }
        };
        let mut outcome = reviewed(&work, preview);
        let kind = work.kind();
        let stored = if in_subtree(work.dataset(), GRANT) {
            flow::store(&self.plans, SESSION, work, grant())
        } else {
            Err(Problem::OutsideGrant(GRANT.into()))
        };
        match stored {
            Ok(plan) => outcome.plan = Some(plan),
            Err(problem) => return self.refuse(shape, outcome, &problem, kind),
        }
        if let Some(notice) = notice {
            outcome.notice(&notice, kind, dataset);
        }
        self.outcome(shape, StatusCode::OK, outcome)
    }

    async fn creation(
        &self,
        shape: Shape,
        form: &CreateInput,
        refusal: Option<Refusal>,
    ) -> Response {
        let found = demo::discovery(&self.storage);
        let frame = frame(&found, shape, "/", "Create dataset");
        show_create(&self.storage, &found, frame, form, refusal).await
    }
}

async fn create_form(
    State(demo): State<Arc<Demo>>,
    headers: HeaderMap,
    ValidForm(form): ValidForm<CreateInput>,
) -> Response {
    if !in_subtree(&form.dataset, GRANT) {
        let outcome = Outcome::dataset(&form.dataset, "Create dataset");
        let problem = Problem::OutsideGrant(GRANT.into());
        return demo.refuse(shape(&headers), outcome, &problem, Kind::Dataset);
    }
    demo.creation(shape(&headers), &form, None).await
}

async fn create(
    State(demo): State<Arc<Demo>>,
    headers: HeaderMap,
    ValidForm(form): ValidForm<CreateInput>,
) -> Response {
    let shape = shape(&headers);
    match prepare(&demo.storage, form.plan(&demo.storage).await).await {
        Ok((work, _)) => demo.review(shape, &form.dataset, Ok(work), None).await,
        Err(refusal) => demo.creation(shape, &form, Some(refusal)).await,
    }
}

async fn snapshot(
    State(demo): State<Arc<Demo>>,
    headers: HeaderMap,
    ValidForm(form): ValidForm<SnapshotForm>,
) -> Response {
    let planned = form.plan(&demo.storage).await;
    let shape = shape(&headers);
    demo.review(shape, &form.dataset, planned, None).await
}

async fn property(
    State(demo): State<Arc<Demo>>,
    headers: HeaderMap,
    ValidForm(form): ValidForm<PropertyForm>,
) -> Response {
    let (setting, action) = match form.action() {
        Ok(action) => action,
        Err(invalid) => return invalid,
    };
    let planned = preview::property(&demo.storage, &form.dataset, setting, action)
        .await
        .map(Work::Property);
    let shape = shape(&headers);
    demo.review(shape, &form.dataset, planned, None).await
}

async fn clone(
    State(demo): State<Arc<Demo>>,
    headers: HeaderMap,
    ValidForm(form): ValidForm<CloneForm>,
) -> Response {
    let storage = &demo.storage;
    let planned = preview::clone::clone_snapshot(storage, &form.snapshot, &form.target).await;
    let dataset = form.snapshot.split('@').next().unwrap_or_default();
    demo.review(shape(&headers), dataset, planned, None).await
}

async fn key(
    State(demo): State<Arc<Demo>>,
    headers: HeaderMap,
    ValidForm(form): ValidForm<KeyForm>,
) -> Response {
    let planned = preview::keys::preview(&demo.storage, &form.dataset, form.action, GRANT).await;
    let shape = shape(&headers);
    demo.review(shape, &form.dataset, planned, None).await
}

async fn destructive(
    State(demo): State<Arc<Demo>>,
    headers: HeaderMap,
    ValidForm(form): ValidForm<DestructiveForm>,
) -> Response {
    let action = match form.action() {
        Ok(action) => action,
        Err(invalid) => return invalid,
    };
    let planned = preview::destructive::preview(&demo.storage, &action, GRANT).await;
    let dataset = action.dataset().unwrap_or_default();
    demo.review(shape(&headers), dataset, planned, None).await
}

/// The checks of the real Apply, then a change in memory. A passphrase is checked and dropped.
async fn apply(
    State(demo): State<Arc<Demo>>,
    headers: HeaderMap,
    ValidForm(form): ValidForm<ApplyForm>,
) -> Response {
    let shape = shape(&headers);
    let no_socket = FilePath::new("");
    let pending = match demo.plans.take(&form.plan, SESSION, &form.confirm) {
        Taken::Ready(pending) => pending,
        Taken::Expired(pending) => {
            let work = &pending.work;
            let outcome = applying(work);
            return demo.refuse(shape, outcome, &Problem::Expired, work.kind());
        }
        Taken::Unconfirmed(pending) => {
            let work = &pending.work;
            let planned = flow::replan(&demo.storage, no_socket, work, &pending.grant).await;
            let notice = Some(Problem::Unconfirmed);
            return demo.review(shape, work.dataset(), planned, notice).await;
        }
        Taken::Missing => {
            let outcome = Outcome::pool("", "Plan not available");
            return demo.refuse(shape, outcome, &Problem::Missing, Kind::Dataset);
        }
    };
    let work = &pending.work;
    let outcome = applying(work);
    if let Err(wrong) = flow::passphrase(work, form.passphrase, form.repeat_passphrase) {
        return demo.refuse(shape, outcome, &Problem::Passphrase(wrong), work.kind());
    }
    if let Err((problem, _)) = pending.recheck(&demo.storage, no_socket).await {
        return demo.refuse(shape, outcome, &problem, work.kind());
    }
    demo.storage.apply(work);
    let message = "Only the example data in memory changed. No host command ran.".into();
    demo.outcome(shape, StatusCode::OK, done(outcome, work, message))
}

fn demo_snapshot() -> live::Event {
    live::Event {
        seq: 0,
        name: "snapshot",
        data: json!({"epoch": "demo", "observed_at": null, "error": null, "tasks": demo::tasks()}),
    }
}

async fn demo_api_tasks() -> Json<Value> {
    Json(demo_snapshot().data)
}

async fn demo_api_history() -> Json<Value> {
    Json(json!({"observed_at": null, "history": {"data": demo::history()}}))
}

/// One synthetic snapshot, then heartbeats. No hub, sampler or session.
async fn demo_events() -> Response {
    let snapshot = demo_snapshot();
    follow(Follow {
        queue: VecDeque::from([sse(String::from("demo-0"), &snapshot)]),
        rx: None,
        hub: None,
        last: 0,
        alive: Box::new(|| true),
    })
}

async fn demo_api_pools() -> Json<serde_json::Value> {
    Json(json!({"source": "demo", "observed_at": null, "pools": demo::pools()}))
}

async fn demo_api_inventory(State(demo): State<Arc<Demo>>) -> Response {
    inventory(&demo::discovery(&demo.storage))
}

async fn demo_metric_history(range: Result<Path<Range>, PathRejection>) -> Response {
    let Ok(Path(range)) = range else {
        return unknown_range();
    };
    let now = unix_now();
    Json(demo::metric_history(now).host(range, now)).into_response()
}

/// One synthetic sample, then heartbeats. No collector or session.
async fn demo_metrics() -> Response {
    let (_tx, rx) = tokio::sync::watch::channel(Some(Arc::new(demo::metrics())));
    latest(rx, Box::new(|| true))
}
