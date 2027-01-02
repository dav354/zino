//! Sign-in, sign-out and session keepalive: the invoking account (ADR 0013), or in the installed
//! service the accounts that the helper verifies (ADR 0049). `providers` has the other way in.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use askama::Template;
use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use tokio::sync::OwnedMutexGuard;

use super::{App, Verifier, Visit, shape, unauthenticated};
use crate::messages::Start;
use crate::session::Member;
use crate::view::{Look, expired, page};
use zino_core::accounts::{Person, Role};
use zino_core::change::Passphrase;
use zino_core::query::Runner;
use zino_core::reason::Reason;
use zino_helper::{self as helper, SignInRequest, Unreachable};
use zino_system::pam::{LoginError, Password};

#[derive(Template)]
#[template(path = "login.html")]
struct LoginPage<'a> {
    host: &'a str,
    read_only: bool,
    /// Whether accounts other than the own one can sign in.
    service: bool,
    /// Whether passwords of Linux accounts count.
    accounts: bool,
    /// The address and the text of each button.
    providers: Vec<[&'a str; 2]>,
    error: Option<&'a str>,
    look: Look,
}

pub(super) fn show<R: Runner, V: Verifier>(
    app: &App<R, V>,
    status: StatusCode,
    error: Option<&str>,
) -> Response {
    let providers = app.sign_ins.get().into_iter();
    let providers = providers.flat_map(|sign_ins| sign_ins.providers());
    page(
        status,
        &LoginPage {
            accounts: accounts(app),
            providers: providers
                .map(|one| [one.name.as_str(), &one.label])
                .collect(),
            host: &app.host,
            read_only: app.writes.get().is_none(),
            service: app.sign_in.get().is_some(),
            error,
            look: app.look_of_nobody(),
        },
    )
}

fn accounts<R: Runner, V: Verifier>(app: &App<R, V>) -> bool {
    let sign_ins = app.sign_ins.get();
    sign_ins.is_none_or(|sign_ins| sign_ins.linux_accounts)
}

pub(super) async fn login_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if app.signed_in(&headers).is_some() {
        return Redirect::to("/").into_response();
    }
    show(&app, StatusCode::OK, None)
}

/// How many sign-ins wait. More could take the connections of those who are signed in.
pub(super) const WAITING: usize = 4;
/// How long a sign-in waits for the one before it.
const QUEUE: Duration = Duration::from_secs(10);
/// How long PAM may take; its modules can ask other hosts.
const ANSWER: Duration = Duration::from_secs(30);
/// How long a refused password keeps the next one waiting.
const DENIAL: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
pub(super) struct LoginForm {
    /// Missing counts as wrong.
    #[serde(default)]
    user: String,
    password: Passphrase,
}

enum Denied {
    /// What the log says; the page never tells.
    Refused(String),
    Busy,
    /// What the log says.
    Unavailable(String),
}

pub(super) async fn login<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    if !accounts(&app) {
        eprintln!("login: denied (the configuration excludes Linux accounts)");
        let error = "Linux accounts cannot sign in here.";
        return show(&app, StatusCode::FORBIDDEN, Some(error));
    }
    let person = match verdict(&app, form).await {
        Ok(person) => person,
        Err(Denied::Busy) => {
            // The helper has the check that hangs, if it is not this process.
            let restart = match app.start() {
                Start::Service => "restart the helper as root with `systemctl restart zino-helper`",
                Start::Terminal => "restart Zino",
            };
            let error = format!(
                "Another sign-in is still being checked. Try again, or {restart} if this stays."
            );
            let page = show(&app, StatusCode::TOO_MANY_REQUESTS, Some(&error));
            return ([(header::CONNECTION, "close")], page).into_response();
        }
        Err(Denied::Unavailable(why)) => {
            eprintln!("login: {why}");
            let error = "Sign-in is unavailable on this host. See the server log.";
            return show(&app, StatusCode::SERVICE_UNAVAILABLE, Some(error));
        }
        Err(Denied::Refused(why)) => {
            eprintln!("login: denied ({why})");
            return show(&app, StatusCode::UNAUTHORIZED, Some("Sign-in failed."));
        }
    };
    match session(&app, &headers, person) {
        Ok(cookie) => ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response(),
        Err(refused) => refused,
    }
}

/// Start a session and return its cookie.
pub(super) fn session<R: Runner, V: Verifier>(
    app: &App<R, V>,
    headers: &HeaderMap,
    member: impl Into<Member>,
) -> Result<String, Response> {
    let now = tokio::time::Instant::now().into_std();
    let token = app.sessions().create(now, member).map_err(|error| {
        eprintln!("login: cannot read /dev/urandom: {error}");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })?;
    let name = app.cookie_name(headers);
    Ok(format!("{name}={token}; Path=/; HttpOnly; SameSite=Strict"))
}

async fn verdict<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    form: LoginForm,
) -> Result<Person, Denied> {
    let place = app.waiting.try_acquire().map_err(|_| Denied::Busy)?;
    let turn = tokio::time::timeout(QUEUE, app.signing_in.clone().lock_owned());
    let checking = turn.await.map_err(|_| Denied::Busy)?;
    drop(place);
    let check = match app.sign_in.get() {
        Some(socket) => tokio::spawn(ask(checking, socket.clone(), form)),
        None => {
            let app = app.clone();
            tokio::task::spawn_blocking(move || own(&checking, &app, &form))
        }
    };
    match tokio::time::timeout(ANSWER, check).await {
        Ok(Ok(verdict)) => verdict,
        Ok(Err(_)) => Err(Denied::Unavailable("the check failed".into())),
        Err(_) => Err(Denied::Unavailable(format!(
            "PAM has not answered for {} s",
            ANSWER.as_secs()
        ))),
    }
}

/// The turn ends when the check is done, even if this client has gone away.
type Turn = OwnedMutexGuard<()>;

/// Let the helper verify any account of this host and say what it may do.
async fn ask(_turn: Turn, socket: PathBuf, form: LoginForm) -> Result<Person, Denied> {
    let request = SignInRequest::new(form.user, form.password);
    let reply = helper::call(&socket, &request).await;
    let reply = reply.map_err(|error| {
        let why = match error {
            Unreachable::NotRunning => "the helper is not running",
            Unreachable::NoAnswer => "the helper does not answer",
        };
        Denied::Unavailable(why.into())
    })?;
    match (reply.result, reply.evidence) {
        (Ok(()), Some(person)) => Ok(person),
        (Err(Reason::Busy), _) => Err(Denied::Busy),
        (Err(Reason::SignInRefused | Reason::BadRequest), _) => {
            Err(Denied::Refused("the log of the helper says why".into()))
        }
        (Err(reason), _) => Err(Denied::Unavailable(format!(
            "the helper refused to check it ({})",
            reason.code()
        ))),
        _ => Err(Denied::Unavailable("the helper named nobody".into())),
    }
}

/// Check the account of this process, which PAM allows without root.
fn own<R: Runner, V: Verifier>(
    _turn: &Turn,
    app: &App<R, V>,
    form: &LoginForm,
) -> Result<Person, Denied> {
    let mut password = Password::from(&form.password);
    // A wrong name takes the way of a wrong password, so neither text nor time tells which it was.
    let known = form.user == app.account.name;
    if !known {
        password.spoil();
    }
    let started = Instant::now();
    let verified = app.verifier.verify(&app.account, password);
    let result = verified.and_then(|()| known.then_some(()).ok_or(LoginError::Rejected));
    if result.is_err() {
        std::thread::sleep(DENIAL.saturating_sub(started.elapsed()));
    }
    match result {
        Ok(()) => Ok(Person {
            name: app.account.name.clone(),
            role: Role::Administrator,
        }),
        Err(LoginError::Unavailable(code)) => Err(Denied::Unavailable(format!(
            "PAM unavailable (code {code})"
        ))),
        Err(denied) => Err(Denied::Refused(format!("{denied:?}"))),
    }
}

pub(super) async fn logout<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if let Some(token) = app.token(&headers) {
        app.sessions().remove(token);
    }
    let cookie = format!(
        "{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0",
        app.cookie_name(&headers)
    );
    ([(header::SET_COOKIE, cookie)], Redirect::to("/login")).into_response()
}

/// A visible task panel counts as activity (ADR 0018).
pub(super) async fn keepalive<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if app.signed_in(&headers).is_none() {
        return unauthenticated();
    }
    StatusCode::NO_CONTENT.into_response()
}

/// The session of someone who may change things, in a `serve` that offers writes through the
/// helper. Every route that changes or reviews something takes it.
pub(crate) struct WriteSession {
    pub(crate) token: String,
    pub(crate) socket: PathBuf,
    pub(crate) visit: Visit,
}

impl<R: Runner, V: Verifier> axum::extract::FromRequestParts<Arc<App<R, V>>> for WriteSession {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        app: &Arc<App<R, V>>,
    ) -> Result<Self, Self::Rejection> {
        let (token, visit) = administrator(&parts.headers, app)?;
        let socket = app.writes.get().ok_or_else(|| {
            (StatusCode::FORBIDDEN, "Zino was started read-only.\n").into_response()
        })?;
        Ok(Self {
            token,
            socket: socket.clone(),
            visit,
        })
    }
}

/// Someone who may change what Zino itself remembers, which needs no helper and works read-only.
pub(super) struct Administrator(pub(super) Visit);

impl<R: Runner, V: Verifier> axum::extract::FromRequestParts<Arc<App<R, V>>> for Administrator {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        app: &Arc<App<R, V>>,
    ) -> Result<Self, Self::Rejection> {
        administrator(&parts.headers, app).map(|(_, visit)| Self(visit))
    }
}

/// The session token and the person behind it, unless it ended or may only look.
fn administrator<R: Runner, V: Verifier>(
    headers: &HeaderMap,
    app: &App<R, V>,
) -> Result<(String, Visit), Response> {
    let token = app
        .token(headers)
        .and_then(|token| Some((token, app.visit(headers)?)));
    let (token, visit) = token.ok_or_else(|| expired(shape(headers), app.look_of_nobody()))?;
    visit
        .may_change()
        .map_err(|note| (StatusCode::FORBIDDEN, format!("{note}\n")).into_response())?;
    Ok((token.to_owned(), visit))
}
