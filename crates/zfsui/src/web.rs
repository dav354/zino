//! Foreground explorer: login, session cookie, read API and dashboard.
//!
//! Writes require a reviewed plan. Every request must name the loopback listener
//! in `Host`, which blocks DNS rebinding; state-changing forms also need a
//! same-origin `Origin` when the browser sends one (ADR 0013).

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

use askama::Template;
use axum::extract::{DefaultBodyLimit, Form, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, Sse};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::demo;
use crate::discovery::{Discovery, Kept, Memory, Observation, discover};
use crate::helper::{self, Reason, Request as HelperRequest, Unreachable};
use crate::host::{Query, Runner, observe_pools};
use crate::live::{self, Hub, Resume};
use crate::maintenance::{self, Observed, Op};
use crate::metrics::{Metrics, Proc, Reader};
use crate::pam::{self, Account, LoginError, Password};
use crate::session::{IDLE, LIFETIME, Sessions};
use crate::task;
use crate::view::{self, Control, Frame, Maintenance, Outcome, Panel};
use crate::zpool::ReadError;

mod datasets;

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
    plans: Mutex<HashMap<String, Plan>>,
    /// Reviewed dataset changes, kept apart so neither apply route can take the other's plan.
    changes: Mutex<HashMap<String, datasets::Pending>>,
}

/// A reviewed operation waiting for Apply: single-use and bound to its session.
struct Plan {
    session: String,
    op: Op,
    pool: String,
    expect: Observed,
    created: Instant,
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
            plans: Mutex::new(HashMap::new()),
            changes: Mutex::new(HashMap::new()),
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
        .route("/login", get(login_page::<R, V>).post(login::<R, V>))
        .route("/logout", post(logout::<R, V>))
        .route("/api/v1/pools", get(api_pools::<R, V>))
        .route("/api/v1/inventory", get(api_inventory::<R, V>))
        .route("/history", get(history_page::<R, V>))
        .route("/api/v1/tasks", get(api_tasks::<R, V>))
        .route("/api/v1/events", get(api_events::<R, V>))
        .route("/api/v1/history", get(api_history::<R, V>))
        .route("/api/v1/keepalive", post(keepalive::<R, V>))
        .route("/pools/{name}/maintenance", post(preview::<R, V>))
        .route("/maintenance/apply", post(apply::<R, V>))
        .route(
            "/changes/snapshot",
            post(datasets::preview_snapshot::<R, V>),
        )
        .route(
            "/changes/property",
            post(datasets::preview_property::<R, V>),
        )
        .route("/changes/apply", post(datasets::apply::<R, V>))
        .route("/api/v1/metrics", get(api_metrics::<R, V>))
        .route("/static/tasks.js", get(|| async { js(SCRIPT) }))
        .route("/static/metrics.js", get(|| async { js(METRICS_SCRIPT) }))
        .route("/static/display.js", get(|| async { js(DISPLAY_SCRIPT) }))
        .with_state(app);
    guarded(routes, port)
}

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

#[derive(Template)]
#[template(path = "login.html")]
struct LoginPage<'a> {
    user: &'a str,
    error: Option<&'a str>,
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
            let changes = match app.writes.get() {
                Some(_) => datasets::changes(app, &found, &name).await,
                None => None,
            };
            view::dataset(&found, frame(name.clone()), &name, snapshots, changes)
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

async fn login_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if app.signed_in(&headers) {
        return Redirect::to("/").into_response();
    }
    page(
        StatusCode::OK,
        &LoginPage {
            user: &app.account.name,
            error: None,
        },
    )
}

#[derive(Deserialize)]
struct LoginForm {
    password: String,
}

async fn login<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    Form(form): Form<LoginForm>,
) -> Response {
    let password = Password::from(form.password);
    let worker = app.clone();
    let result =
        tokio::task::spawn_blocking(move || worker.verifier.verify(&worker.account, password))
            .await
            .unwrap_or(Err(LoginError::Unavailable(-1)));
    let user = &app.account.name;
    match result {
        Ok(()) => match app.sessions().create(Instant::now().into_std()) {
            Ok(token) => {
                let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict");
                ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response()
            }
            Err(_) => {
                eprintln!("login: cannot read /dev/urandom");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        },
        Err(LoginError::Unavailable(code)) => {
            eprintln!("login: PAM unavailable (code {code})");
            let error = Some("Sign-in is unavailable on this host. See the server log.");
            page(StatusCode::SERVICE_UNAVAILABLE, &LoginPage { user, error })
        }
        Err(denied) => {
            eprintln!("login: denied ({denied:?})");
            page(
                StatusCode::UNAUTHORIZED,
                &LoginPage {
                    user,
                    error: Some("Sign-in failed."),
                },
            )
        }
    }
}

async fn logout<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if let Some(token) = token(&headers) {
        app.sessions().remove(token);
    }
    let cookie = format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0");
    ([(header::SET_COOKIE, cookie)], Redirect::to("/login")).into_response()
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

async fn read_history(runner: &impl Runner) -> Result<Vec<task::Entry>, ReadError> {
    let zed = runner.run(Query::ZedHistory).await;
    let units = runner.run(Query::UnitHistory).await;
    task::history(zed.capture(), units.capture())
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

/// A visible task panel counts as activity (ADR 0018).
async fn keepalive<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if !app.signed_in(&headers) {
        return unauthenticated();
    }
    StatusCode::NO_CONTENT.into_response()
}

impl<R: Runner, V: Verifier> App<R, V> {
    /// Controls from the shared sample; a preview re-reads before planning.
    fn maintenance(&self, found: &Discovery, pool: &str) -> Option<Maintenance> {
        let guid = found
            .pools
            .as_ref()
            .ok()?
            .iter()
            .find(|p| p.name == pool)?
            .guid;
        let (tasks, _, error) = self.hub.tasks();
        if error.is_some() || !maintenance::valid_pool_name(pool) {
            return None;
        }
        let tasks: Vec<_> = tasks.into_iter().filter(|t| t.pool == pool).collect();
        // Work under this name with another GUID means the pool was replaced.
        if tasks.iter().any(|t| t.pool_guid != guid) {
            return None;
        }
        Some(Maintenance::new(
            pool,
            &maintenance::summarize(guid, &tasks),
        ))
    }

    /// A fresh unprivileged reading of one pool's state.
    async fn observe(&self, pool: &str) -> Result<Option<Observed>, ReadError> {
        let status = self.runner.run(Query::TaskStatus).await;
        maintenance::observe(status.capture(), pool)
    }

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

    /// Store a plan for this session, dropping expired ones.
    fn plan(&self, session: &str, op: Op, pool: &str, expect: Observed) -> Option<String> {
        let id = crate::session::random_token().ok()?;
        let mut plans = self.plans.lock().unwrap_or_else(|p| p.into_inner());
        plans.retain(|_, plan| plan.created.elapsed() < PLAN_LIFETIME);
        plans.insert(
            id.clone(),
            Plan {
                session: session.into(),
                op,
                pool: pool.into(),
                expect,
                created: Instant::now(),
            },
        );
        Some(id)
    }
}

fn blank(pool: &str, heading: &str) -> Outcome {
    Outcome {
        heading: heading.into(),
        problem: None,
        message: None,
        pool: pool.into(),
        dataset: None,
        apply: "/maintenance/apply",
        state_title: "Observed state",
        state: Vec::new(),
        command: None,
        plan: None,
        retry: None,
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
        Reason::NotGranted => {
            "The running helper was not started with --datasets for this dataset, or with another one. Nothing ran."
        }
        Reason::Exists => "A snapshot with this name already exists. Nothing ran.",
        Reason::Unverified => {
            "The helper ran the command, but the result could not be read back. Check the dataset before retrying."
        }
        Reason::Unsupported => {
            "The pool, dataset type, a pool feature or a received or temporary value does not allow this change. Nothing ran."
        }
        Reason::ScopeChanged => {
            "The dataset granted to the helper was renamed, replaced or removed. Restart the helper. Nothing ran."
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

#[derive(Deserialize)]
struct PreviewForm {
    op: String,
}

/// Build a plan from a fresh reading and show what Apply would run.
async fn preview<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    Path(pool): Path<String>,
    Form(form): Form<PreviewForm>,
) -> Response {
    let Some(session) = token(&headers)
        .filter(|_| app.signed_in(&headers))
        .map(str::to_owned)
    else {
        return unauthenticated();
    };
    let Some(socket) = app.writes.get() else {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    };
    let (Some(op), true) = (Op::parse(&form.op), maintenance::valid_pool_name(&pool)) else {
        return (StatusCode::BAD_REQUEST, "Unknown operation or pool name.\n").into_response();
    };
    planned(&app, &session, socket, op, &pool).await
}

async fn planned<R: Runner, V: Verifier>(
    app: &App<R, V>,
    session: &str,
    socket: &std::path::Path,
    op: Op,
    pool: &str,
) -> Response {
    let mut outcome = blank(pool, "Review");
    let observed = match app.observe(pool).await {
        Ok(Some(observed)) => observed,
        Ok(None) => {
            outcome.problem = Some(format!("Pool {pool} is not imported. Nothing was planned."));
            return app.outcome(StatusCode::NOT_FOUND, outcome).await;
        }
        Err(error) => {
            outcome.problem = Some(format!(
                "Could not read pool status: {}. Nothing was planned.",
                view::describe(error)
            ));
            return app.outcome(StatusCode::BAD_GATEWAY, outcome).await;
        }
    };
    outcome.heading = format!("Review: {}", op.label(&observed));
    outcome.state = maintenance::describe(&observed);
    if !op.allowed(&observed) {
        outcome.problem = Some(refusal(Reason::NotAllowed).into());
        return app.outcome(StatusCode::CONFLICT, outcome).await;
    }
    match helper::call(socket, &HelperRequest::hello()).await {
        Ok(hello) if hello.ok && !hello.read_only => {}
        Ok(_) => {
            outcome.problem = Some(refusal(Reason::ReadOnly).into());
            return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
        }
        Err(Unreachable::NotRunning) => {
            outcome.problem = Some(
                "No helper is running for your account. Start it in a second terminal with `sudo zfsui helper`, then preview again."
                    .into(),
            );
            outcome.retry = Some(Control::new(pool, op, &observed));
            return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
        }
        Err(Unreachable::NoAnswer) => {
            outcome.problem = Some("The helper did not answer. Nothing was planned.".into());
            return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
        }
    }
    outcome.message = Some(op.effect().into());
    outcome.command = Some(format!(
        "{} {}",
        crate::host::ZPOOL,
        op.args(pool).join(" ")
    ));
    outcome.plan = app.plan(session, op, pool, observed);
    if outcome.plan.is_none() {
        outcome.problem = Some("Could not create a plan. Nothing was planned.".into());
        return app
            .outcome(StatusCode::INTERNAL_SERVER_ERROR, outcome)
            .await;
    }
    app.outcome(StatusCode::OK, outcome).await
}

#[derive(Deserialize)]
struct ApplyForm {
    plan: String,
}

/// Apply a plan once, after checking it is this session's, recent and still true.
async fn apply<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(form): Form<ApplyForm>,
) -> Response {
    let Some(session) = token(&headers)
        .filter(|_| app.signed_in(&headers))
        .map(str::to_owned)
    else {
        return unauthenticated();
    };
    let Some(socket) = app.writes.get() else {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    };
    // Taking it under the lock makes every plan single-use, even across tabs.
    // Another session can neither use nor discard it.
    let plan = {
        let mut plans = app.plans.lock().unwrap_or_else(|p| p.into_inner());
        match plans.get(&form.plan) {
            Some(plan) if plan.session == session => plans.remove(&form.plan),
            _ => None,
        }
    };
    let Some(plan) = plan else {
        let mut outcome = blank("", "Plan not available");
        outcome.problem = Some(
            "This plan was already applied, belongs to another session or no longer exists. Nothing ran."
                .into(),
        );
        return app.outcome(StatusCode::GONE, outcome).await;
    };
    let retry = |observed: &Observed| Some(Control::new(&plan.pool, plan.op, observed));
    let mut outcome = blank(&plan.pool, plan.op.label(&plan.expect));
    if plan.created.elapsed() >= PLAN_LIFETIME {
        outcome.problem = Some("The preview is older than two minutes. Nothing ran.".into());
        outcome.retry = retry(&plan.expect);
        return app.outcome(StatusCode::CONFLICT, outcome).await;
    }
    match app.observe(&plan.pool).await {
        Ok(Some(now)) if now == plan.expect => {}
        Ok(Some(now)) => {
            outcome.problem = Some(refusal(Reason::Stale).into());
            outcome.state = maintenance::describe(&now);
            outcome.retry = retry(&now);
            return app.outcome(StatusCode::CONFLICT, outcome).await;
        }
        Ok(None) => {
            outcome.problem = Some(refusal(Reason::UnknownPool).into());
            return app.outcome(StatusCode::CONFLICT, outcome).await;
        }
        Err(error) => {
            outcome.problem = Some(format!(
                "Could not read pool status: {}. Nothing ran.",
                view::describe(error)
            ));
            return app.outcome(StatusCode::BAD_GATEWAY, outcome).await;
        }
    }
    let answer = helper::call(
        socket,
        &HelperRequest::apply(plan.op, &plan.pool, plan.expect.clone()),
    )
    .await;
    // Let the task panel show the result without waiting for the next sample.
    app.hub.sample(&app.runner).await;
    let status = match answer {
        Ok(response) => {
            if let Some(observed) = &response.observed {
                outcome.state = maintenance::describe(observed);
            }
            match response.reason {
                None => {
                    outcome.heading = format!("Done: {}", plan.op.label(&plan.expect));
                    outcome.message =
                        Some("The helper ran the command. The task panel follows the work.".into());
                    StatusCode::OK
                }
                Some(reason) => {
                    outcome.problem = Some(refusal(reason).into());
                    if reason == Reason::Stale {
                        outcome.retry = response.observed.as_ref().and_then(retry);
                    }
                    if reason == Reason::CommandFailed {
                        StatusCode::BAD_GATEWAY
                    } else {
                        StatusCode::CONFLICT
                    }
                }
            }
        }
        Err(Unreachable::NotRunning) => {
            outcome.problem = Some("No helper is running for your account. Nothing ran.".into());
            StatusCode::SERVICE_UNAVAILABLE
        }
        Err(Unreachable::NoAnswer) => {
            // The command may have run; never claim either way.
            outcome.problem = Some(
                "The helper did not answer in time. Check the pool and the task panel before trying again."
                    .into(),
            );
            StatusCode::GATEWAY_TIMEOUT
        }
    };
    app.outcome(status, outcome).await
}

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
async fn api_events<R: Runner, V: Verifier>(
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

fn sse(id: String, event: &live::Event) -> SseEvent {
    SseEvent::default()
        .id(id)
        .event(event.name)
        .data(event.data.to_string())
}

struct Follow {
    queue: VecDeque<SseEvent>,
    rx: Option<broadcast::Receiver<Arc<live::Event>>>,
    hub: Option<Arc<Hub>>,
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
async fn api_metrics<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = token(&headers)
        .filter(|t| app.session_valid(t))
        .map(str::to_owned)
    else {
        return unauthenticated();
    };
    let rx = app.metrics.subscribe(app.reader.clone());
    latest(rx, Box::new(move || app.session_valid(&token)))
}

/// One synthetic sample, then heartbeats. No collector or session.
async fn demo_metrics() -> Response {
    let (_tx, rx) = tokio::sync::watch::channel(Some(Arc::new(demo::metrics())));
    latest(rx, Box::new(|| true))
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

/// Binary units with one decimal, e.g. `960.0 MiB`.
pub fn iec(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// UTC timestamp with second precision.
pub fn rfc3339(time: SystemTime) -> String {
    let secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Howard Hinnant's days-to-civil algorithm.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_units() {
        assert_eq!(iec(0), "0 B");
        assert_eq!(iec(1023), "1023 B");
        assert_eq!(iec(1024), "1.0 KiB");
        assert_eq!(iec(125_952), "123.0 KiB");
        assert_eq!(iec(1_006_632_960), "960.0 MiB");
        assert_eq!(iec(u64::MAX), "16.0 EiB");
    }

    #[test]
    fn utc_timestamps() {
        let at = |secs| rfc3339(UNIX_EPOCH + Duration::from_secs(secs));
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(at(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(at(1_797_552_000), "2026-12-18T00:00:00Z");
        assert_eq!(at(4_102_444_799), "2099-12-31T23:59:59Z");
    }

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
