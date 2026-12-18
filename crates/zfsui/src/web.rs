//! Foreground explorer: login, session cookie, read API and dashboard.
//!
//! There are no mutating routes. Every request must name the loopback listener
//! in `Host`, which blocks DNS rebinding; state-changing forms also need a
//! same-origin `Origin` when the browser sends one (ADR 0013).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use askama::Template;
use axum::extract::{DefaultBodyLimit, Form, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::demo;
use crate::discovery::{Discovery, Kept, Memory, Observation, discover};
use crate::host::{Runner, observe_pools};
use crate::pam::{self, Account, LoginError, Password};
use crate::session::{IDLE, LIFETIME, Sessions};
use crate::view::{self, Frame};
use crate::zpool::ReadError;

const COOKIE: &str = "zfsui_session";
const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; \
                   frame-ancestors 'none'; base-uri 'none'";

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
}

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
        Arc::new(Self {
            runner,
            verifier,
            account,
            port,
            sessions: Mutex::new(Sessions::new(idle, lifetime)),
            memory: Mutex::new(Memory::default()),
        })
    }

    /// One round of every query, with retained copies attached to failed sections.
    async fn read(&self) -> Discovery {
        let mut found = discover(&self.runner).await;
        self.memory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(&mut found);
        found
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, Sessions> {
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn signed_in(&self, headers: &HeaderMap) -> bool {
        token(headers).is_some_and(|token| self.sessions().touch(token, Instant::now()))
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
        .route("/api/v1/inventory", get(demo_api_inventory));
    guarded(routes, port)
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

fn render(found: &Discovery, user: Option<&str>, uri: &Uri, target: Target) -> Response {
    let path = uri.path().to_owned();
    match target {
        Target::Dashboard => view::dashboard(found, Frame::new(found, user, path, "Pools".into())),
        Target::Pool(name) => view::pool(found, Frame::new(found, user, path, name.clone()), &name),
        Target::Dataset(name) => {
            view::dataset(found, Frame::new(found, user, path, name.clone()), &name)
        }
    }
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
    render(&found, Some(&app.account.name), uri, target)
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

async fn demo_dashboard(uri: Uri) -> Response {
    render(&demo::discovery(), None, &uri, Target::Dashboard)
}

async fn demo_pool(uri: Uri, Path(name): Path<String>) -> Response {
    render(&demo::discovery(), None, &uri, Target::Pool(name))
}

async fn demo_dataset(uri: Uri, Path(name): Path<String>) -> Response {
    render(&demo::discovery(), None, &uri, Target::Dataset(name))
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
        Ok(()) => match app.sessions().create(Instant::now()) {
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
    inventory(&app.read().await)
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
