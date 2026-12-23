//! Server-sent events for tasks and host metrics.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event as SseEvent, Sse};
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use tokio::sync::broadcast;

use super::{App, HEARTBEAT, Verifier, token, unauthenticated};
use crate::host::Runner;
use crate::live::{self, Hub, Resume};
use crate::metrics::{Range, unix_now};

/// Sample on a short interval while work runs, otherwise rarely, while anyone listens.
async fn keep_sampling<R: Runner, V: Verifier>(app: Arc<App<R, V>>) {
    loop {
        let wait = if app.hub.busy() {
            live::BUSY
        } else {
            live::IDLE
        };
        tokio::time::sleep(wait).await;
        if !app.hub.keep_sampling() {
            break;
        }
        app.hub.sample(&app.runner).await;
    }
}

/// Tasks over SSE: a snapshot or the missed events first, then changes.
pub(super) async fn api_events<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = token(&headers)
        .filter(|t| app.session_valid(t))
        .map(str::to_owned)
    else {
        return unauthenticated();
    };
    // Subscribe before reading state so no event falls between the two.
    let rx = app.hub.receiver();
    let last_id = headers.get("last-event-id").and_then(|v| v.to_str().ok());
    let hub = app.hub.clone();
    let (queue, last) = match hub.resume(last_id) {
        Resume::Replay { through, events } => {
            app.fresh_tasks().await;
            let queue = events.iter().map(|e| sse(hub.id(e.seq), e)).collect();
            (queue, through)
        }
        Resume::Snapshot => {
            if last_id.is_some() {
                hub.sample(&app.runner).await;
            } else {
                app.fresh_tasks().await;
            }
            let snapshot = hub.snapshot();
            (
                VecDeque::from([sse(hub.id(snapshot.seq), &snapshot)]),
                snapshot.seq,
            )
        }
    };
    if hub.start_sampling() {
        tokio::spawn(keep_sampling(app.clone()));
    }
    follow(Follow {
        queue,
        rx: Some(rx),
        hub: Some(hub),
        last,
        alive: Box::new(move || app.session_valid(&token)),
    })
}

pub(super) fn sse(id: String, event: &live::Event) -> SseEvent {
    SseEvent::default()
        .id(id)
        .event(event.name)
        .data(event.data.to_string())
}

pub(super) struct Follow {
    pub(super) queue: VecDeque<SseEvent>,
    pub(super) rx: Option<broadcast::Receiver<Arc<live::Event>>>,
    pub(super) hub: Option<Arc<Hub>>,
    /// Highest sequence already queued; older broadcasts are duplicates.
    pub(super) last: u64,
    pub(super) alive: Box<dyn Fn() -> bool + Send>,
}

pub(super) fn follow(state: Follow) -> Response {
    let stream = futures_util::stream::unfold(state, |mut f| async move {
        loop {
            if !(f.alive)() {
                return None;
            }
            if let Some(event) = f.queue.pop_front() {
                return Some((Ok::<_, Infallible>(event), f));
            }
            let received = match f.rx.as_mut() {
                Some(rx) => tokio::time::timeout(HEARTBEAT, rx.recv()).await.ok(),
                None => {
                    tokio::time::sleep(HEARTBEAT).await;
                    None
                }
            };
            let (Some(received), Some(hub)) = (received, f.hub.clone()) else {
                if !(f.alive)() {
                    return None;
                }
                return Some((Ok(SseEvent::default().comment("heartbeat")), f));
            };
            match received {
                Ok(event) if event.seq <= f.last => {}
                Ok(event) => {
                    f.last = event.seq;
                    f.queue.push_back(sse(hub.id(event.seq), &event));
                }
                // Too slow for the bounded queue: start over from the current state.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let snapshot = hub.snapshot();
                    f.last = snapshot.seq;
                    f.queue.push_back(sse(hub.id(snapshot.seq), &snapshot));
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(stream).into_response()
}

/// Live host load for dashboards. The stream is not session activity (ADR 0020).
pub(super) async fn api_metrics<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = token(&headers)
        .filter(|t| app.session_valid(t))
        .map(str::to_owned)
    else {
        return unauthenticated();
    };
    let rx = app.metrics.subscribe();
    latest(rx, Box::new(move || app.session_valid(&token)))
}

/// Averages and peaks for the charts. Like the stream, reading them is not session activity.
pub(super) async fn api_metric_history<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    range: Result<Path<Range>, PathRejection>,
) -> Response {
    if !token(&headers).is_some_and(|t| app.session_valid(t)) {
        return unauthenticated();
    }
    let Ok(Path(range)) = range else {
        return unknown_range();
    };
    Json(app.metrics.history().host(range, unix_now())).into_response()
}

pub(super) fn unknown_range() -> Response {
    let body = Json(serde_json::json!({ "error": "unknown_range" }));
    (StatusCode::BAD_REQUEST, body).into_response()
}

/// Send the newest sample whenever it changes; intermediate values are skipped.
pub(super) fn latest(
    rx: tokio::sync::watch::Receiver<Option<Arc<Value>>>,
    alive: Box<dyn Fn() -> bool + Send>,
) -> Response {
    let stream =
        futures_util::stream::unfold((rx, alive, true), |(mut rx, alive, first)| async move {
            loop {
                if !alive() {
                    return None;
                }
                let ready = first && rx.borrow().is_some();
                if !ready {
                    match tokio::time::timeout(HEARTBEAT, rx.changed()).await {
                        Ok(Ok(())) => {}
                        // The demo's sender is gone after its single sample.
                        Ok(Err(_)) => {
                            tokio::time::sleep(HEARTBEAT).await;
                            if !alive() {
                                return None;
                            }
                            let event = SseEvent::default().comment("heartbeat");
                            return Some((Ok::<_, Infallible>(event), (rx, alive, false)));
                        }
                        Err(_) => {
                            if !alive() {
                                return None;
                            }
                            let event = SseEvent::default().comment("heartbeat");
                            return Some((Ok(event), (rx, alive, false)));
                        }
                    }
                }
                let sample = rx.borrow_and_update().clone();
                if let Some(sample) = sample {
                    let event = SseEvent::default()
                        .event("metrics")
                        .data(sample.to_string());
                    return Some((Ok(event), (rx, alive, false)));
                }
            }
        });
    Sse::new(stream).into_response()
}
