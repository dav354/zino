//! Server-sent events for tasks and host metrics.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event as SseEvent, Sse};
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use tokio::sync::broadcast;

use super::{App, HEARTBEAT, Verifier, token, unauthenticated};
use crate::live::{self, Hub, Resume};
use zino_core::query::Runner;
use zino_system::metrics::{Range, unix_now};

/// Sample on a short interval while work runs, otherwise rarely, while anyone listens.
async fn keep_sampling<R: Runner, V: Verifier>(app: Arc<App<R, V>>) {
    loop {
        app.attend();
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
    let Some(token) = token(&headers, app.port)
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
        rx,
        hub,
        last,
        alive: Box::new(move || app.session_valid(&token)),
    })
}

/// A stream that a proxy such as nginx passes on at once instead of collecting it.
fn unbuffered(
    stream: impl futures_util::Stream<Item = Result<SseEvent, Infallible>> + Send + 'static,
) -> Response {
    ([("x-accel-buffering", "no")], Sse::new(stream)).into_response()
}

fn sse(id: String, event: &live::Event) -> SseEvent {
    SseEvent::default()
        .id(id)
        .event(event.name)
        .data(event.data.to_string())
}

struct Follow {
    queue: VecDeque<SseEvent>,
    rx: broadcast::Receiver<Arc<live::Event>>,
    hub: Arc<Hub>,
    /// Highest sequence already queued; older broadcasts are duplicates.
    last: u64,
    alive: Box<dyn Fn() -> bool + Send>,
}

fn follow(state: Follow) -> Response {
    let stream = futures_util::stream::unfold(state, |mut f| async move {
        loop {
            if !(f.alive)() {
                return None;
            }
            if let Some(event) = f.queue.pop_front() {
                return Some((Ok::<_, Infallible>(event), f));
            }
            let Ok(received) = tokio::time::timeout(HEARTBEAT, f.rx.recv()).await else {
                if !(f.alive)() {
                    return None;
                }
                return Some((Ok(SseEvent::default().comment("heartbeat")), f));
            };
            match received {
                Ok(event) if event.seq <= f.last => {}
                Ok(event) => {
                    f.last = event.seq;
                    f.queue.push_back(sse(f.hub.id(event.seq), &event));
                }
                // Too slow for the bounded queue: start over from the current state.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let snapshot = f.hub.snapshot();
                    f.last = snapshot.seq;
                    f.queue.push_back(sse(f.hub.id(snapshot.seq), &snapshot));
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    unbuffered(stream)
}

/// Live host load for dashboards. The stream is not session activity (ADR 0037).
pub(super) async fn api_metrics<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = token(&headers, app.port)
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
    RawQuery(query): RawQuery,
) -> Response {
    if !token(&headers, app.port).is_some_and(|t| app.session_valid(t)) {
        return unauthenticated();
    }
    let Ok(Path(range)) = range else {
        return unknown_range();
    };
    // `devices` asks for all of them, `devices=sda,sdb` for these.
    let names = query.as_deref().and_then(|query| {
        let (key, names) = query.split_once('=').unwrap_or((query, ""));
        (key == "devices").then(|| names.split(',').filter(|name| !name.is_empty()).collect())
    });
    let wanted = |device: &str| {
        names
            .as_ref()
            .is_some_and(|names: &Vec<_>| names.is_empty() || names.contains(&device))
    };
    let report = app.metrics.history().report(range, unix_now(), wanted);
    Json(report).into_response()
}

fn unknown_range() -> Response {
    let body = Json(serde_json::json!({ "error": "unknown_range" }));
    (StatusCode::BAD_REQUEST, body).into_response()
}

/// Send the newest sample whenever it changes; intermediate values are skipped.
fn latest(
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
                    let news = tokio::time::timeout(HEARTBEAT, rx.changed()).await;
                    // The session may have ended in the meantime.
                    if !alive() {
                        return None;
                    }
                    match news {
                        Ok(Ok(())) => {}
                        Ok(Err(_)) => return None,
                        Err(_) => {
                            let event = SseEvent::default().comment("heartbeat");
                            return Some((Ok::<_, Infallible>(event), (rx, alive, false)));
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
    unbuffered(stream)
}
