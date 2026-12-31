//! The read-only JSON API.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::{Value, json};

use super::{App, Verifier, unauthenticated};
use crate::locked;
use zino_core::discovery::{Discovery, Kept};
use zino_core::format::rfc3339;
use zino_core::query::{Runner, observe_pools, read_history};
use zino_core::zpool::ReadError;

pub(super) async fn api_pools<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if app.signed_in(&headers).is_none() {
        return unauthenticated();
    }
    let now = SystemTime::now();
    let pools = observe_pools(&app.runner).await;
    let kept = locked(&app.memory).retain_pools(&pools, now);
    let observed_at = rfc3339(now);
    match (pools, kept) {
        (Ok(pools), _) => Json(json!({"observed_at": observed_at, "pools": pools})).into_response(),
        (Err(error), kept) => {
            let mut body = json!({"observed_at": observed_at, "error": error});
            if let Some(kept) = kept {
                body["stale"] =
                    json!({"observed_at": rfc3339(kept.observed_at), "pools": kept.data});
            }
            (StatusCode::BAD_GATEWAY, Json(body)).into_response()
        }
    }
}

/// One round of every fixed query; the client supplies no target.
pub(super) async fn api_inventory<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if app.signed_in(&headers).is_none() {
        return unauthenticated();
    }
    inventory(&*app.read().await)
}

pub(super) async fn api_history<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if app.signed_in(&headers).is_none() {
        return unauthenticated();
    }
    let now = SystemTime::now();
    let entries = read_history(&app.runner).await;
    Json(json!({"observed_at": rfc3339(now), "history": section(&entries, &None)})).into_response()
}

pub(super) async fn api_tasks<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if app.signed_in(&headers).is_none() {
        return unauthenticated();
    }
    app.fresh_tasks().await;
    Json(app.hub.snapshot().data).into_response()
}

pub(super) async fn api_schedules<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if app.signed_in(&headers).is_none() {
        return unauthenticated();
    }
    let found = app.read().await;
    let schedules = app.schedules(&found).await;
    Json(json!({
        "observed_at": rfc3339(found.observed_at),
        "schedules": schedules.schedules,
        "gaps": schedules.gaps,
    }))
    .into_response()
}

/// Known temperatures in °C by pool and disk, and the disks with SMART findings, after the reading that a page started. Like the
/// stream, this is not session activity (ADR 0018).
pub(super) async fn api_temperatures<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if !app
        .token(&headers)
        .is_some_and(|token| app.session_valid(token))
    {
        return unauthenticated();
    }
    app.temperatures.settled().await;
    let found = app.known().await;
    let pools = found.status.iter().flat_map(|topology| &topology.pools);
    let (mut celsius, mut findings) = (BTreeMap::new(), BTreeMap::new());
    for (name, root) in pools {
        let disks = root.readable().into_iter();
        let known = disks.filter_map(|guid| Some((guid, app.temperatures.of(guid)?)));
        let known: Vec<_> = known.collect();
        let bad = known
            .iter()
            .filter(|(_, reading)| reading.findings.is_some());
        findings.insert(
            name,
            bad.map(|(guid, _)| guid.to_string()).collect::<Vec<_>>(),
        );
        let warm = known
            .iter()
            .filter_map(|(guid, r)| Some((*guid, r.celsius?)));
        celsius.insert(name, warm.collect::<BTreeMap<_, _>>());
    }
    Json(json!({"celsius": celsius, "findings": findings})).into_response()
}

/// Each section carries data or its own error, so one failed probe hides nothing else.
pub(super) fn inventory(found: &Discovery) -> Response {
    // Without either listing there is no inventory to show, only diagnostics.
    let status = if found.pools.is_err() && found.datasets.is_err() {
        StatusCode::BAD_GATEWAY
    } else {
        StatusCode::OK
    };
    let (versions, stale) = (&found.versions, &found.stale);
    let mut topology = section(&found.status, &stale.status);
    if let Ok(current) = &found.status {
        topology["errors"] = json!(current.errors);
    } else if let Some(kept) = &stale.status {
        topology["stale"]["errors"] = json!(kept.data.errors);
    }
    let body = json!({
        "observed_at": rfc3339(found.observed_at),
        "versions": {
            "userland": section(&versions.userland, &stale.userland),
            "module": section(&versions.module, &stale.module),
            "mismatch": versions.mismatch(),
        },
        "pools": section(&found.pools, &stale.pools),
        "topology": topology,
        "features": section(&found.features, &stale.features),
        "datasets": section(&found.datasets, &stale.datasets),
        "properties": section(&found.properties, &stale.properties),
    });
    (status, Json(body)).into_response()
}

/// `data` is current; `stale` is the last successful reading kept in memory.
fn section<T: Serialize>(result: &Result<T, ReadError>, kept: &Option<Kept<T>>) -> Value {
    match (result, kept) {
        (Ok(data), _) => json!({ "data": data }),
        (Err(error), None) => json!({ "error": error }),
        (Err(error), Some(kept)) => json!({
            "error": error,
            "stale": { "observed_at": rfc3339(kept.observed_at), "data": kept.data },
        }),
    }
}
