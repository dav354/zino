//! Foreground explorer: login, session cookie, read API and dashboard.
//!
//! Writes require a reviewed plan. Every request must name the loopback listener
//! in `Host`, which blocks DNS rebinding; state-changing forms also need a
//! same-origin `Origin` when the browser sends one (ADR 0013).

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::time::Instant;

use askama::Template;
use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use serde_json::{Value, json};

use crate::discovery::{Discovery, Kept, Memory, Observation, discover};
pub use crate::format::{iec, rfc3339};
use crate::helper::Reason;
use crate::host::{Runner, observe_pools, read_history};
use crate::live::{self, Hub};
use crate::metrics::{Metrics, Proc, Reader};
use crate::pam::{self, Account, LoginError, Password};
use crate::session::{IDLE, LIFETIME, Sessions};
use crate::view::{self, Frame, Outcome, Panel};
use crate::zpool::ReadError;

pub(crate) mod auth;
mod datasets;
mod demo;
mod maintenance;
mod plans;
mod stream;

pub use demo::demo_router;

const COOKIE: &str = "zfsui_session";
const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; script-src 'self'; \
                   connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
const SCRIPT: &str = include_str!("../static/tasks.js");
const METRICS_SCRIPT: &str = include_str!("../static/metrics.js");
const DISPLAY_SCRIPT: &str = include_str!("../static/display.js");
/// A comment on an idle stream keeps proxies open and rechecks the session.
pub const HEARTBEAT: Duration = Duration::from_secs(15);

/// Checks a password for the invoking account. Blocking.
pub trait Verifier: Send + Sync + 'static {
    fn verify(&self, account: &Account, password: Password) -> Result<(), LoginError>;
}

/// The live verifier: Linux-PAM with the `login` service.
pub struct Pam;

impl Verifier for Pam {
    fn verify(&self, account: &Account, password: Password) -> Result<(), LoginError> {
        pam::verify(account, password)
    }
}

pub struct App<R, V> {
    runner: R,
    verifier: V,
    account: Account,
    port: u16,
    sessions: Mutex<Sessions>,
    memory: Mutex<Memory>,
    /// The latest inventory and its completion time.
    reading: tokio::sync::Mutex<Option<(Instant, Arc<Discovery>)>>,
    hub: Arc<Hub>,
    metrics: Arc<Metrics>,
    reader: Arc<dyn Reader>,
    /// The helper socket; set only when `serve` runs without `--read-only`.
    writes: std::sync::OnceLock<std::path::PathBuf>,
    plans: plans::Plans<maintenance::Plan>,
    /// Reviewed dataset changes, kept apart so neither apply route can take the other's plan.
    changes: plans::Plans<datasets::Pending>,
}

/// How long a preview may be applied.
pub const PLAN_LIFETIME: Duration = Duration::from_secs(120);

impl<R: Runner, V: Verifier> App<R, V> {
    pub fn new(runner: R, verifier: V, account: Account, port: u16) -> Arc<Self> {
        Self::with_timeouts(runner, verifier, account, port, IDLE, LIFETIME)
    }

    pub fn with_timeouts(
        runner: R,
        verifier: V,
        account: Account,
        port: u16,
        idle: Duration,
        lifetime: Duration,
    ) -> Arc<Self> {
        Self::with_reader(
            runner,
            verifier,
            account,
            port,
            idle,
            lifetime,
            Arc::new(Proc),
        )
    }

    /// Like [`Self::with_timeouts`] with a replacement for the metric files.
    pub fn with_reader(
        runner: R,
        verifier: V,
        account: Account,
        port: u16,
        idle: Duration,
        lifetime: Duration,
        reader: Arc<dyn Reader>,
    ) -> Arc<Self> {
        Arc::new(Self {
            runner,
            verifier,
            account,
            port,
            sessions: Mutex::new(Sessions::new(idle, lifetime)),
            memory: Mutex::new(Memory::default()),
            reading: tokio::sync::Mutex::new(None),
            hub: Arc::new(Hub::default()),
            metrics: Arc::new(Metrics::default()),
            reader,
            writes: std::sync::OnceLock::new(),
            plans: plans::Plans::new(),
            changes: plans::Plans::new(),
        })
    }

    pub fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }

    /// Offer maintenance through the helper at `socket` (ADR 0022).
    pub fn enable_writes(&self, socket: std::path::PathBuf) {
        let _ = self.writes.set(socket);
    }

    /// One round of every query, with retained copies attached to failed sections.
    async fn read(&self) -> Arc<Discovery> {
        let mut last = self.reading.lock().await;
        if let Some((completed, found)) = last.as_ref()
            && completed.elapsed() < live::BUSY
        {
            return found.clone();
        }
        let mut found = discover(&self.runner).await;
        self.memory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(&mut found);
        let found = Arc::new(found);
        *last = Some((Instant::now(), found.clone()));
        found
    }

    async fn fresh_tasks(&self) {
        self.hub.refresh(&self.runner, live::BUSY).await;
    }

    async fn panel(&self) -> Panel {
        self.fresh_tasks().await;
        let (tasks, _, error) = self.hub.tasks();
        Panel::new(&tasks, error, true, self.writes.get().is_some())
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, Sessions> {
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn signed_in(&self, headers: &HeaderMap) -> bool {
        token(headers).is_some_and(|token| self.sessions().touch(token, Instant::now().into_std()))
    }

    /// Like [`Self::signed_in`] but without counting as activity.
    fn session_valid(&self, token: &str) -> bool {
        self.sessions().valid(token, Instant::now().into_std())
    }
}

pub fn router<R: Runner, V: Verifier>(app: Arc<App<R, V>>) -> Router {
    let port = app.port;
    let routes = Router::new()
        .route("/", get(dashboard::<R, V>))
        .route("/pools/{name}", get(pool_page::<R, V>))
        .route("/datasets/{*name}", get(dataset_page::<R, V>))
        .route(
            "/login",
            get(auth::login_page::<R, V>).post(auth::login::<R, V>),
        )
        .route("/logout", post(auth::logout::<R, V>))
        .route("/api/v1/pools", get(api_pools::<R, V>))
        .route("/api/v1/inventory", get(api_inventory::<R, V>))
        .route("/history", get(history_page::<R, V>))
        .route("/api/v1/tasks", get(api_tasks::<R, V>))
        .route("/api/v1/events", get(stream::api_events::<R, V>))
        .route("/api/v1/history", get(api_history::<R, V>))
        .route("/api/v1/keepalive", post(auth::keepalive::<R, V>))
        .route(
            "/pools/{name}/maintenance",
            post(maintenance::preview::<R, V>),
        )
        .route("/maintenance/apply", post(maintenance::apply::<R, V>))
        .route(
            "/changes/snapshot",
            post(datasets::preview_snapshot::<R, V>),
        )
        .route(
            "/changes/property",
            post(datasets::preview_property::<R, V>),
        )
        .route("/changes/create", post(datasets::preview_create::<R, V>))
        .route("/changes/key", post(datasets::preview_key::<R, V>))
        .route("/changes/clone", post(datasets::preview_clone::<R, V>))
        .route("/changes/compare", post(datasets::compare::<R, V>))
        .route("/changes/restore", post(datasets::preview_restore::<R, V>))
        .route(
            "/changes/destructive",
            post(datasets::preview_destructive::<R, V>),
        )
        .route("/changes/apply", post(datasets::apply::<R, V>))
        .route("/api/v1/metrics", get(stream::api_metrics::<R, V>))
        .route("/static/tasks.js", get(|| async { js(SCRIPT) }))
        .route("/static/metrics.js", get(|| async { js(METRICS_SCRIPT) }))
        .route("/static/display.js", get(|| async { js(DISPLAY_SCRIPT) }))
        .with_state(app);
    guarded(routes, port)
}

/// An embedded script; the CSP allows nothing else.
fn js(body: &'static str) -> Response {
    let kind = "text/javascript; charset=utf-8";
    ([(header::CONTENT_TYPE, kind)], body).into_response()
}

fn guarded(routes: Router, port: u16) -> Router {
    routes
        .layer(DefaultBodyLimit::max(4096))
        .layer(middleware::from_fn_with_state(port, guard))
}

async fn guard(State(port): State<u16>, request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok());
    let allowed = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let mut response = match host {
        Some(host) if allowed.iter().any(|a| a == host) => {
            let safe = matches!(*request.method(), Method::GET | Method::HEAD);
            let origin = request.headers().get(header::ORIGIN);
            let same_origin =
                origin.is_none_or(|o| o.as_bytes() == format!("http://{host}").as_bytes());
            if safe || same_origin {
                next.run(request).await
            } else {
                (StatusCode::FORBIDDEN, "Cross-origin request refused.\n").into_response()
            }
        }
        _ => (StatusCode::MISDIRECTED_REQUEST, "Unexpected Host header.\n").into_response(),
    };
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CACHE_CONTROL, "no-store"),
        (header::CONTENT_SECURITY_POLICY, CSP),
        // `no-referrer` makes Chromium send `Origin: null` on form posts, failing the check above.
        (header::REFERRER_POLICY, "same-origin"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

fn token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

pub(crate) fn page(status: StatusCode, template: &impl Template) -> Response {
    match template.render() {
        Ok(html) => (status, Html(html)).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Which page a request selected. The name is only a lookup key, never an argument.
enum Target {
    Dashboard,
    Pool(String),
    Dataset(String),
}

async fn live_page<R: Runner, V: Verifier>(
    app: &App<R, V>,
    headers: &HeaderMap,
    uri: &Uri,
    target: Target,
) -> Response {
    if !app.signed_in(headers) {
        return Redirect::to("/login").into_response();
    }
    let found = app.read().await;
    let panel = app.panel().await;
    let frame = |title| {
        Frame::new(
            &found,
            Some(&app.account.name),
            uri.path().into(),
            title,
            panel,
        )
    };
    match target {
        Target::Dashboard => view::dashboard(&found, frame("Pools".into())),
        Target::Pool(name) => {
            let maintenance = app
                .writes
                .get()
                .and_then(|_| app.maintenance(&found, &name));
            view::pool(&found, frame(name.clone()), &name, maintenance)
        }
        Target::Dataset(name) => {
            let snapshots =
                crate::dataset::observe_snapshots(&app.runner, &found.datasets, &name).await;
            let dependencies =
                crate::dataset::observe_dependencies(&app.runner, &found.datasets, &name).await;
            let changes = match app.writes.get() {
                Some(_) => datasets::changes(app, &found, &name, dependencies.as_ref().ok()).await,
                None => None,
            };
            view::dataset(
                &found,
                frame(name.clone()),
                &name,
                snapshots,
                dependencies,
                changes,
            )
        }
    }
}

async fn dashboard<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    live_page(&app, &headers, &uri, Target::Dashboard).await
}

async fn pool_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    Path(name): Path<String>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Pool(name)).await
}

async fn dataset_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    Path(name): Path<String>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Dataset(name)).await
}

async fn api_pools<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if !app.signed_in(&headers) {
        return unauthenticated();
    }
    let now = SystemTime::now();
    let pools = observe_pools(&app.runner).await;
    let kept = app
        .memory
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain_pools(&pools, now);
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
async fn api_inventory<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if !app.signed_in(&headers) {
        return unauthenticated();
    }
    inventory(&*app.read().await)
}

async fn history_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !app.signed_in(&headers) {
        return Redirect::to("/login").into_response();
    }
    let found = app.read().await;
    let panel = app.panel().await;
    let entries = read_history(&app.runner).await;
    let user = Some(app.account.name.as_str());
    let frame = Frame::new(&found, user, uri.path().into(), "History".into(), panel);
    view::history(&found, frame, &entries)
}

async fn api_history<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if !app.signed_in(&headers) {
        return unauthenticated();
    }
    let now = SystemTime::now();
    let entries = read_history(&app.runner).await;
    Json(json!({"observed_at": rfc3339(now), "history": section(&entries, &None)})).into_response()
}

async fn api_tasks<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if !app.signed_in(&headers) {
        return unauthenticated();
    }
    app.fresh_tasks().await;
    Json(app.hub.snapshot().data).into_response()
}

impl<R: Runner, V: Verifier> App<R, V> {
    /// Render a maintenance page inside the usual frame.
    async fn outcome(&self, status: StatusCode, outcome: Outcome) -> Response {
        let found = self.read().await;
        let panel = self.panel().await;
        let frame = Frame::new(
            &found,
            Some(&self.account.name),
            "/maintenance".into(),
            outcome.heading.clone(),
            panel,
        );
        view::outcome(&found, frame, status, outcome)
    }
}

/// A form body; any malformed or unexpected field is one plain 400.
pub(crate) struct ValidForm<T>(pub(crate) T);

impl<T: serde::de::DeserializeOwned, S: Send + Sync> axum::extract::FromRequest<S>
    for ValidForm<T>
{
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        axum::Form::<T>::from_request(request, state)
            .await
            .map(|axum::Form(form)| Self(form))
            .map_err(|_| (StatusCode::BAD_REQUEST, "Invalid form.\n").into_response())
    }
}

/// An HTML checkbox: absent is false, `on` is true, anything else is invalid.
pub(crate) fn checkbox<'de, D: serde::Deserializer<'de>>(field: D) -> Result<bool, D::Error> {
    use serde::Deserialize;
    match Option::<String>::deserialize(field)?.as_deref() {
        None => Ok(false),
        Some("on") => Ok(true),
        Some(_) => Err(serde::de::Error::custom(
            "a checkbox is either absent or on",
        )),
    }
}

/// What a refusal means for the operator. Never raw command output.
fn refusal(reason: Reason) -> &'static str {
    match reason {
        Reason::ReadOnly => "The helper was started with --read-only and refuses every operation.",
        Reason::Stale => "The pool changed after the preview. Nothing ran.",
        Reason::NotAllowed => "The current state does not allow this operation. Nothing ran.",
        Reason::UnknownPool | Reason::IdentityChanged => {
            "The pool is no longer imported under this name and GUID. Nothing ran."
        }
        Reason::StatusFailed => "The helper could not read the native state. Nothing ran.",
        Reason::OutputLimit => {
            "The comparison exceeded the native output limit. Choose closer snapshots."
        }
        Reason::UnsafeFile => {
            "Could not safely open a regular file and its destination directory. Symlinks, mount crossings, and setuid or setgid files are refused."
        }
        Reason::FileTooLarge => "The source exceeds the 1 GiB restore limit.",
        Reason::NoSpace => {
            "The filesystem does not have enough available space to restore the file."
        }
        Reason::DestinationExists => "The destination already exists. It was not overwritten.",
        Reason::RestoreTimeout => {
            "Restore stopped before publication because its deadline expired or the client disconnected."
        }
        Reason::RestoreFailed => {
            "Could not stage, verify or publish the copy. No new file was published."
        }
        Reason::NotGranted => {
            "The running helper was not started with --datasets for this dataset, or with another one. Nothing ran."
        }
        Reason::Exists => "A dataset or snapshot with this name already exists. Nothing ran.",
        Reason::Unverified => {
            "The helper ran the command, but the result could not be read back. Check the dataset before retrying."
        }
        Reason::Unsupported => {
            "The pool, dataset type, a pool feature or a received or temporary value does not allow this change. Nothing ran."
        }
        Reason::ScopeChanged => {
            "The dataset granted to the helper was renamed, replaced or removed. Restart the helper. Nothing ran."
        }
        Reason::UnsafeKeyFile => {
            "The configured key file must be a root-owned regular file with mode 0400 or 0600, with 8 to 512 bytes and an optional final newline. Its path must not use symlinks. Nothing ran."
        }
        Reason::KeyUnchanged => {
            "OpenZFS refused the operation. The key and mount state did not change. Check the passphrase or whether the filesystem is busy."
        }
        Reason::KeyPartlyApplied => {
            "Only part of the key operation completed. Check whether the filesystem is mounted and whether its key is loaded before retrying."
        }
        Reason::Busy => {
            "The helper is still running an earlier change. Nothing ran. Check that change's result before trying again."
        }
        Reason::TimedOut => "The native reading took too long. Nothing ran.",
        Reason::TargetNotWritable => {
            "Your account cannot create files in the target directory. The helper restores only where you could write yourself. Nothing was written."
        }
        Reason::CommandFailed => "zpool reported a failure. Check the observed state below.",
        Reason::WrongPeer => "The helper serves a different account.",
        Reason::BadRequest
        | Reason::UnsupportedVersion
        | Reason::UnknownOperation
        | Reason::InvalidPool => {
            "The helper did not accept the request. Restart serve and the helper from the same zfsui build."
        }
    }
}

fn unauthenticated() -> Response {
    let body = Json(json!({"error": "unauthenticated"}));
    (StatusCode::UNAUTHORIZED, body).into_response()
}

/// Each section carries data or its own error, so one failed probe hides nothing else.
fn inventory(found: &Discovery) -> Response {
    let (source, observed_at) = match found.observation {
        Observation::Live(time) => ("live", json!(rfc3339(time))),
        Observation::Demo => ("demo", Value::Null),
    };
    // Without either listing there is no inventory to show, only diagnostics.
    let status = if found.pools.is_err() && found.datasets.is_err() {
        StatusCode::BAD_GATEWAY
    } else {
        StatusCode::OK
    };
    let (versions, stale) = (&found.versions, &found.stale);
    let body = json!({
        "source": source,
        "observed_at": observed_at,
        "versions": {
            "userland": section(&versions.userland, &stale.userland),
            "module": section(&versions.module, &stale.module),
            "mismatch": versions.mismatch(),
        },
        "pools": section(&found.pools, &stale.pools),
        "topology": section(&found.status, &stale.status),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_cookie_parsing() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; zfsui_session=abc; b=2"),
        );
        assert_eq!(token(&headers), Some("abc"));
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("zfsui_sessionx=abc"),
        );
        assert_eq!(token(&headers), None);
    }
}
