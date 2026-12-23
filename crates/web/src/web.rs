//! Foreground explorer: login, session cookie, read API and dashboard.
//!
//! Writes require a reviewed plan. Every request must name the loopback listener
//! in `Host`, which blocks DNS rebinding; state-changing forms also need a
//! same-origin `Origin` when the browser sends one (ADR 0013).

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::time::Instant;

use axum::extract::{DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use serde_json::{Value, json};

use crate::live::{self, Hub};
use crate::messages::Kind;
use crate::pam::{self, Account, LoginError, Password};
use crate::session::{IDLE, LIFETIME, Sessions};
use crate::view::{self, Frame, Outcome, Panel, Shape, Site, dataset::Tab};
use crate::workflow::Problem;
use crate::workflow::datasets::Pending;
use crate::workflow::maintenance::Plan;
use crate::workflow::plans::Plans;
use zino_core::discovery::{Discovery, Kept, Memory, discover};
pub use zino_core::format::{iec, rfc3339};
use zino_core::query::{Query, Runner, observe_pools, read_history};
use zino_core::reason::Reason;
use zino_core::zpool::ReadError;
use zino_system::metrics::{Metrics, Proc, Range, Reader, unix_now};

mod assets;
pub(crate) mod auth;
mod datasets;
mod maintenance;
mod stream;

/// Browsers share cookies between ports, so each server needs its own name.
fn cookie_name(port: u16) -> String {
    format!("zino_session_{port}")
}
const CSP: &str = "default-src 'none'; style-src 'self'; script-src 'self'; \
                   connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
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
    /// Shown in the header, so that two open hosts are never confused.
    host: String,
    port: u16,
    sessions: Mutex<Sessions>,
    /// Held while PAM checks a password; the next sign-in waits for its turn.
    signing_in: Arc<tokio::sync::Mutex<()>>,
    memory: Mutex<Memory>,
    /// The latest inventory and its completion time.
    reading: tokio::sync::Mutex<Option<(Instant, Arc<Discovery>)>>,
    hub: Arc<Hub>,
    metrics: Arc<Metrics>,
    reader: Arc<dyn Reader>,
    /// The helper socket; set only when `serve` runs without `--read-only`.
    writes: std::sync::OnceLock<std::path::PathBuf>,
    plans: Plans<Plan>,
    /// Reviewed dataset changes, kept apart so neither apply route can take the other's plan.
    changes: Plans<Pending>,
    /// The helper's last known work on files.
    job: Mutex<Option<zino_core::change::Job>>,
    /// Held while the job is followed, so that one task does it.
    following: tokio::sync::Mutex<()>,
}

pub use crate::workflow::PLAN_LIFETIME;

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
            host: std::fs::read_to_string("/proc/sys/kernel/hostname")
                .map_or_else(|_| "this host".into(), |name| name.trim().into()),
            port,
            sessions: Mutex::new(Sessions::new(idle, lifetime)),
            signing_in: Arc::default(),
            memory: Mutex::new(Memory::default()),
            reading: tokio::sync::Mutex::new(None),
            hub: Arc::new(Hub::default()),
            metrics: Arc::new(Metrics::default()),
            reader,
            writes: std::sync::OnceLock::new(),
            plans: Plans::new(),
            changes: Plans::new(),
            job: Mutex::default(),
            following: tokio::sync::Mutex::default(),
        })
    }

    pub fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }

    /// Measure the host load until the process ends (ADR 0037).
    pub async fn measure(self: Arc<Self>) {
        self.metrics.collect(self.reader.clone()).await;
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
        let writes = self.writes.get().is_some();
        Panel::new(
            &tasks,
            &self.hub.operations(),
            error,
            &self.hub.pool_errors(),
            writes,
        )
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, Sessions> {
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn signed_in(&self, headers: &HeaderMap) -> bool {
        token(headers, self.port)
            .is_some_and(|token| self.sessions().touch(token, Instant::now().into_std()))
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
        .route("/settings", get(settings_page::<R, V>))
        .route("/pools/{name}", get(pool_page::<R, V>))
        .route("/pools/{name}/disks/{guid}", get(disk_page::<R, V>))
        .route("/datasets/{*name}", get(dataset_page::<R, V>))
        .route("/snapshots/{*name}", get(snapshot_page::<R, V>))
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
            get(datasets::snapshot_form::<R, V>).post(datasets::preview_snapshot::<R, V>),
        )
        .route(
            "/changes/property",
            get(datasets::property_form::<R, V>).post(datasets::preview_property::<R, V>),
        )
        .route(
            "/changes/create",
            get(datasets::create_form::<R, V>).post(datasets::preview_create::<R, V>),
        )
        .route("/changes/rewrite", post(datasets::preview_rewrite::<R, V>))
        .route("/jobs/stop", post(datasets::stop::<R, V>))
        .route("/changes/key", post(datasets::preview_key::<R, V>))
        .route("/changes/clone", post(datasets::preview_clone::<R, V>))
        .route("/changes/compare", post(datasets::compare::<R, V>))
        .route("/changes/restore", post(datasets::preview_restore::<R, V>))
        .route(
            "/changes/destructive",
            post(datasets::preview_destructive::<R, V>),
        )
        .route(
            "/changes/destroy-snapshots",
            post(datasets::preview_selection::<R, V>),
        )
        .route("/changes/apply", post(datasets::apply::<R, V>))
        .route("/api/v1/metrics", get(stream::api_metrics::<R, V>))
        .route(
            "/api/v1/metrics/history/{range}",
            get(stream::api_metric_history::<R, V>),
        )
        .merge(assets::routes())
        .with_state(app);
    routes
        .layer(DefaultBodyLimit::max(4096))
        .layer(middleware::from_fn_with_state(port, guard))
}

async fn guard(State(port): State<u16>, request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok());
    // Browsers leave out the default port.
    let suffix = if port == 80 {
        String::new()
    } else {
        format!(":{port}")
    };
    let allowed = [format!("127.0.0.1{suffix}"), format!("localhost{suffix}")];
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
    // Only the embedded styles and scripts say otherwise.
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    for (name, value) in [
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

fn token(headers: &HeaderMap, port: u16) -> Option<&str> {
    let name = cookie_name(port);
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(name.as_str())?.strip_prefix('='))
}

/// The part of the page HTMX asked for. A forged header changes only the markup around an answer.
fn shape(headers: &HeaderMap) -> Shape {
    if !headers.contains_key("hx-request") || restores_history(headers) {
        return Shape::Page;
    }
    match headers.get("hx-target").map(HeaderValue::as_bytes) {
        Some(b"workspace") => Shape::Workspace,
        Some(b"dialog-body") => Shape::Dialog,
        _ => Shape::Page,
    }
}

/// HTMX reloads a page of its history and takes the workspace out of the full document.
fn restores_history(headers: &HeaderMap) -> bool {
    headers.contains_key("hx-history-restore-request")
}

/// The answer to a page request without a valid session.
///
/// HTMX follows a plain redirect itself and would put the sign-in page into the fragment.
fn sign_in(headers: &HeaderMap) -> Response {
    match shape(headers) {
        Shape::Page if !restores_history(headers) => Redirect::to("/login").into_response(),
        shape => view::expired(shape),
    }
}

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
            let facts = app.hub.facts().remove(&name).unwrap_or_default();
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
                .map_err(|access| crate::messages::no_smart(&access)),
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
            let snapshots =
                zino_core::dataset::observe_snapshots(&app.runner, &found.datasets, &name).await;
            let dependencies =
                zino_core::dataset::observe_dependencies(&app.runner, &found.datasets, &name).await;
            let access = app.access_note(&name).await;
            let changes = datasets::changes(&found, &name, dependencies.as_ref().ok(), access);
            let tab = Tab::from_query(uri.query());
            let settable = match tab {
                // An unknown name costs no further reading.
                Some(Tab::Overview)
                    if found
                        .datasets
                        .as_ref()
                        .is_ok_and(|all| all.contains_key(&name)) =>
                {
                    Some({
                        let query = Query::SettableOf(name.clone());
                        crate::preview::readable(&app.runner, query, &name).await
                    })
                }
                _ => None,
            };
            let selection = view::dataset::Selection {
                snapshots,
                dependencies,
                settable,
                job: app.job(&name),
            };
            view::dataset::dataset(&found, frame(name.clone()), &name, tab, selection, changes)
        }
        Target::Snapshot(name) => {
            let dataset = name.split('@').next().unwrap_or_default();
            let selection = view::dataset::Selection {
                snapshots: zino_core::dataset::observe_snapshots(
                    &app.runner,
                    &found.datasets,
                    dataset,
                )
                .await,
                dependencies: zino_core::dataset::observe_dependencies(
                    &app.runner,
                    &found.datasets,
                    dataset,
                )
                .await,
                settable: None,
                job: None,
            };
            let access = app.access_note(dataset).await;
            let dependencies = selection.dependencies.as_ref().ok();
            let changes = datasets::changes(&found, dataset, dependencies, access);
            view::dataset::snapshot(&found, frame(name.clone()), &name, selection, changes)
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

async fn settings_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    live_page(&app, &headers, &uri, Target::Settings).await
}

async fn pool_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    Path(name): Path<String>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Pool(name)).await
}

async fn disk_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    Path((pool, guid)): Path<(String, String)>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Disk(pool, guid)).await
}

async fn dataset_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    Path(name): Path<String>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Dataset(name)).await
}

async fn snapshot_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    Path(name): Path<String>,
) -> Response {
    live_page(&app, &headers, &uri, Target::Snapshot(name)).await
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
        return sign_in(&headers);
    }
    let found = app.read().await;
    let panel = app.panel().await;
    let entries = read_history(&app.runner).await;
    let site = app.site(shape(&headers));
    let frame = Frame::new(&found, site, uri.path().into(), "History".into(), panel);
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

/// Run an Apply to its end and record its result, even if the browser goes away meanwhile.
async fn detached(apply: impl Future<Output = Response> + Send + 'static) -> Response {
    match tokio::spawn(apply).await {
        Ok(response) => response,
        Err(error) => match error.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        },
    }
}

impl<R: Runner, V: Verifier> App<R, V> {
    /// The disks behind these device nodes, with their load during the last hour.
    async fn disks(&self, paths: Vec<String>) -> view::pool::Disks {
        let devices = self.reader.devices(paths).await;
        let history = self.metrics.history();
        let with_load = devices.into_iter().map(|(path, device)| {
            let busy = history.read(&format!("busy:{}", device.name), Range::Hour, unix_now());
            let busy = busy.into_iter().map(|p| p.map(|(average, _)| average));
            let busy = busy.collect();
            (path, view::pool::Disk { device, busy })
        });
        with_load.collect()
    }

    fn site(&self, shape: Shape) -> Site<'_> {
        Site {
            host: &self.host,
            user: &self.account.name,
            shape,
        }
    }

    /// Render a preview, refusal or result inside the usual frame.
    async fn outcome(&self, shape: Shape, status: StatusCode, outcome: Outcome) -> Response {
        let found = self.read().await;
        let panel = self.panel().await;
        let frame = Frame::new(
            &found,
            self.site(shape),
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
            .map_err(|error| {
                let status = match error.status() {
                    StatusCode::PAYLOAD_TOO_LARGE => StatusCode::PAYLOAD_TOO_LARGE,
                    _ => StatusCode::BAD_REQUEST,
                };
                (status, "Invalid form. Nothing ran.\n").into_response()
            })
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

/// The HTTP status of a problem; the text and code come from [`crate::messages`].
fn problem_status(problem: &Problem) -> StatusCode {
    match problem {
        Problem::Access(_) | Problem::NotRunning => StatusCode::SERVICE_UNAVAILABLE,
        Problem::Planning(refusal) => datasets::status(refusal.kind),
        Problem::OutsideGrant(_) => StatusCode::FORBIDDEN,
        Problem::TooLarge | Problem::RequestTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        Problem::NoPlan => StatusCode::INTERNAL_SERVER_ERROR,
        Problem::Missing => StatusCode::GONE,
        Problem::Passphrase(_) => StatusCode::BAD_REQUEST,
        Problem::Helper(Reason::CommandFailed) => StatusCode::BAD_GATEWAY,
        Problem::JobEnded
        | Problem::Expired
        | Problem::Unconfirmed
        | Problem::Changed(_)
        | Problem::Helper(_) => StatusCode::CONFLICT,
        Problem::UnknownOutcome => StatusCode::GATEWAY_TIMEOUT,
        Problem::Partial { cause, .. } => problem_status(cause),
    }
}

impl<R: Runner, V: Verifier> App<R, V> {
    /// Show `problem` with an operation of `kind` on `target` and answer with its status.
    async fn refuse(
        &self,
        shape: Shape,
        outcome: Outcome,
        problem: &Problem,
        kind: Kind,
        target: &str,
    ) -> Response {
        let outcome = refused(outcome, problem, kind, target);
        self.outcome(shape, problem_status(problem), outcome).await
    }
}

/// `outcome` with `problem` and the state that explains it.
fn refused(mut outcome: Outcome, problem: &Problem, kind: Kind, target: &str) -> Outcome {
    outcome.notice(problem, kind, target);
    if outcome.state.is_empty() {
        outcome.state = problem.state().to_vec();
    }
    outcome
}

fn unauthenticated() -> Response {
    let body = Json(json!({"error": "unauthenticated"}));
    (StatusCode::UNAUTHORIZED, body).into_response()
}

/// Each section carries data or its own error, so one failed probe hides nothing else.
fn inventory(found: &Discovery) -> Response {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_cookie_parsing() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; zino_session_8080=abc; b=2"),
        );
        assert_eq!(token(&headers, 8080), Some("abc"));
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("zino_sessionx=abc"),
        );
        assert_eq!(token(&headers, 8080), None);
    }
}
