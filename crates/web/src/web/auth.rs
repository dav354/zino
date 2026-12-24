//! Sign-in, sign-out and session keepalive with the invoking account (ADR 0013).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use askama::Template;
use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use super::{App, Verifier, cookie_name, shape, token, unauthenticated};
use crate::pam::{LoginError, Password};
use crate::view::{Shape, expired, page};
use zino_core::query::Runner;

#[derive(Template)]
#[template(path = "login.html")]
struct LoginPage<'a> {
    host: &'a str,
    read_only: bool,
    error: Option<&'a str>,
}

pub(super) async fn login_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if app.signed_in(&headers) {
        return Redirect::to("/").into_response();
    }
    page(
        StatusCode::OK,
        &LoginPage {
            host: &app.host,
            read_only: app.writes.get().is_none(),
            error: None,
        },
    )
}

/// How long a sign-in waits for the one before it.
const QUEUE: Duration = Duration::from_secs(10);
/// How long PAM may take; its modules can ask other hosts.
const ANSWER: Duration = Duration::from_secs(30);
/// How long a refused password keeps the next one waiting, whatever delay PAM has.
const DENIAL: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
pub(super) struct LoginForm {
    /// Missing counts as wrong.
    #[serde(default)]
    user: String,
    password: String,
}

pub(super) async fn login<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    Form(form): Form<LoginForm>,
) -> Response {
    let mut password = Password::from(form.password);
    // A wrong name takes the way of a wrong password, so neither text nor time tells which it was.
    let known = form.user == app.account.name;
    if !known {
        password.spoil();
    }
    let read_only = app.writes.get().is_none();
    let turn = tokio::time::timeout(QUEUE, app.signing_in.clone().lock_owned());
    let Ok(checking) = turn.await else {
        let error = Some(
            "Another sign-in is still being checked. Try again, or restart Zino if this stays.",
        );
        return page(
            StatusCode::TOO_MANY_REQUESTS,
            &LoginPage {
                host: &app.host,
                read_only,
                error,
            },
        );
    };
    let worker = app.clone();
    let check = tokio::task::spawn_blocking(move || {
        // Released when PAM is done, even if this client has gone away.
        let _checking = checking;
        let started = Instant::now();
        let verified = worker.verifier.verify(&worker.account, password);
        let result = verified.and_then(|()| known.then_some(()).ok_or(LoginError::Rejected));
        if result.is_err() {
            std::thread::sleep(DENIAL.saturating_sub(started.elapsed()));
        }
        result
    });
    let result = match tokio::time::timeout(ANSWER, check).await {
        Ok(result) => result.unwrap_or(Err(LoginError::Unavailable(-1))),
        Err(_) => {
            eprintln!("login: PAM has not answered for {} s", ANSWER.as_secs());
            Err(LoginError::Unavailable(-1))
        }
    };
    match result {
        Ok(()) => match app
            .sessions()
            .create(tokio::time::Instant::now().into_std())
        {
            Ok(token) => {
                let cookie = format!(
                    "{}={token}; Path=/; HttpOnly; SameSite=Strict",
                    cookie_name(app.port)
                );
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
            page(
                StatusCode::SERVICE_UNAVAILABLE,
                &LoginPage {
                    host: &app.host,
                    read_only,
                    error,
                },
            )
        }
        Err(denied) => {
            eprintln!("login: denied ({denied:?})");
            page(
                StatusCode::UNAUTHORIZED,
                &LoginPage {
                    host: &app.host,
                    read_only,
                    error: Some("Sign-in failed."),
                },
            )
        }
    }
}

pub(super) async fn logout<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if let Some(token) = token(&headers, app.port) {
        app.sessions().remove(token);
    }
    let cookie = format!(
        "{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0",
        cookie_name(app.port)
    );
    ([(header::SET_COOKIE, cookie)], Redirect::to("/login")).into_response()
}

/// A visible task panel counts as activity (ADR 0018).
pub(super) async fn keepalive<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    if !app.signed_in(&headers) {
        return unauthenticated();
    }
    StatusCode::NO_CONTENT.into_response()
}

/// A signed-in session in a `serve` that offers writes through the helper.
pub(crate) struct WriteSession {
    pub(crate) token: String,
    pub(crate) socket: PathBuf,
    /// Which part of the page to answer with; presentation only.
    pub(crate) shape: Shape,
}

impl<R: Runner, V: Verifier> axum::extract::FromRequestParts<Arc<App<R, V>>> for WriteSession {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        app: &Arc<App<R, V>>,
    ) -> Result<Self, Self::Rejection> {
        let shape = shape(&parts.headers);
        let token = token(&parts.headers, app.port)
            .filter(|_| app.signed_in(&parts.headers))
            .ok_or_else(|| expired(shape))?;
        let socket = app.writes.get().ok_or_else(|| {
            (StatusCode::FORBIDDEN, "Zino was started read-only.\n").into_response()
        })?;
        Ok(Self {
            token: token.to_owned(),
            socket: socket.clone(),
            shape,
        })
    }
}
