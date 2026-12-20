//! The demo router: synthetic data only, no account, session or host reader.

use std::collections::VecDeque;
use std::sync::Arc;

use axum::extract::Path;
use axum::http::Uri;
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use super::stream::{Follow, follow, latest, sse};
use super::{DISPLAY_SCRIPT, METRICS_SCRIPT, SCRIPT, guarded, inventory, js};
use crate::demo;
use crate::discovery::Discovery;
use crate::live;
use crate::view::{self, Frame, Panel};

/// The demo router has no account, session store, verifier or host reader.
pub fn demo_router(port: u16) -> Router {
    let routes = Router::new()
        .route("/", get(demo_dashboard))
        .route("/pools/{name}", get(demo_pool))
        .route("/datasets/{*name}", get(demo_dataset))
        .route("/api/v1/pools", get(demo_api_pools))
        .route("/api/v1/inventory", get(demo_api_inventory))
        .route("/history", get(demo_history))
        .route("/api/v1/tasks", get(demo_api_tasks))
        .route("/api/v1/events", get(demo_events))
        .route("/api/v1/history", get(demo_api_history))
        .route("/api/v1/metrics", get(demo_metrics))
        .route("/static/tasks.js", get(|| async { js(SCRIPT) }))
        .route("/static/metrics.js", get(|| async { js(METRICS_SCRIPT) }))
        .route("/static/display.js", get(|| async { js(DISPLAY_SCRIPT) }));
    guarded(routes, port)
}

fn demo_panel() -> Panel {
    Panel::new(&demo::tasks(), None, false, false)
}

fn demo_frame<'a>(found: &'a Discovery, uri: Uri, title: &str) -> Frame<'a> {
    Frame::new(found, None, uri.path().into(), title.into(), demo_panel())
}

async fn demo_dashboard(uri: Uri) -> Response {
    let found = demo::discovery();
    view::dashboard(&found, demo_frame(&found, uri, "Pools"))
}

async fn demo_pool(uri: Uri, Path(name): Path<String>) -> Response {
    let found = demo::discovery();
    view::pool(&found, demo_frame(&found, uri, &name), &name, None)
}

async fn demo_dataset(uri: Uri, Path(name): Path<String>) -> Response {
    let found = demo::discovery();
    view::dataset(
        &found,
        demo_frame(&found, uri, &name),
        &name,
        Ok(demo::snapshots(&name)),
        Ok(Default::default()),
        None,
    )
}

async fn demo_history(uri: Uri) -> Response {
    let found = demo::discovery();
    let frame = demo_frame(&found, uri, "History");
    view::history(&found, frame, &Ok(demo::history()))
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

async fn demo_api_inventory() -> Response {
    inventory(&demo::discovery())
}

/// One synthetic sample, then heartbeats. No collector or session.
async fn demo_metrics() -> Response {
    let (_tx, rx) = tokio::sync::watch::channel(Some(Arc::new(demo::metrics())));
    latest(rx, Box::new(|| true))
}
