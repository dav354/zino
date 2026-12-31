//! The two visits of a browser that signs in through a provider of identities (ADR 0009).

use std::sync::Arc;

use askama::Template;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{AppendHeaders, IntoResponse, Redirect, Response};

use super::{App, ValidForm, Verifier, auth, cookie, own_address};
use crate::oidc::{PATIENCE, Returned};
use crate::view::{Look, page};
use zino_core::oidc::Fault;
use zino_core::query::Runner;

/// Binds the answer of a provider to the browser that asked. The provider sends the browser back
/// from another site, so unlike the session this cookie cannot be `Strict`.
fn binding(port: u16) -> String {
    format!("zino_login_{port}")
}

fn bind(port: u16, value: &str, seconds: u64) -> String {
    let name = binding(port);
    format!("{name}={value}; Path=/login; HttpOnly; SameSite=Lax; Max-Age={seconds}")
}

pub(super) async fn begin<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (Some(sign_ins), Some(own)) = (
        app.sign_ins.get(),
        own_address(&headers, app.port, app.origin.get()),
    ) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !sign_ins.providers().any(|provider| provider.name == name) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match sign_ins.begin(&name, &own).await {
        Ok(begun) => {
            let cookie = bind(
                app.cookie_port(&headers),
                &begun.browser,
                PATIENCE.as_secs(),
            );
            ([(header::SET_COOKIE, cookie)], Redirect::to(&begun.address)).into_response()
        }
        Err(fault) => refuse(&app, app.cookie_port(&headers), &name, &fault),
    }
}

pub(super) async fn finish<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    Path(name): Path<String>,
    headers: HeaderMap,
    ValidForm(returned): ValidForm<Returned>,
) -> Response {
    let Some(sign_ins) = app.sign_ins.get() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let port = app.cookie_port(&headers);
    let binding = binding(port);
    let finished = sign_ins.finish(&name, cookie(&headers, &binding), returned);
    let member = match finished.await {
        Ok(member) => member,
        Err(fault) => return refuse(&app, port, &name, &fault),
    };
    eprintln!("login: {:?} signed in as {:?}", member.name, member.role);
    let session = match auth::session(&app, &headers, member) {
        Ok(session) => session,
        Err(refused) => return refused,
    };
    let done = AppendHeaders([
        (header::SET_COOKIE, session),
        (header::SET_COOKIE, bind(port, "", 0)),
    ]);
    // A redirect would still count as sent by the site of the provider, and the browser would
    // leave out the `Strict` cookie. The place is fixed, so nobody can lead it elsewhere.
    let look = app.look_of_nobody();
    (done, page(StatusCode::OK, &SignedIn { look })).into_response()
}

#[derive(Template)]
#[template(path = "signed-in.html")]
struct SignedIn {
    look: Look,
}

/// Tell the person what they can do about it, and the log what was wrong.
fn refuse<R: Runner, V: Verifier>(
    app: &App<R, V>,
    port: u16,
    name: &str,
    fault: &Fault,
) -> Response {
    // The name comes from the address.
    eprintln!("login: denied by provider {name:?} ({fault})");
    let sign_ins = app.sign_ins.get().into_iter();
    let mut providers = sign_ins.flat_map(|sign_ins| sign_ins.providers());
    let label = providers.find(|provider| provider.name == name);
    let label = label.map_or(name, |provider| &provider.label);
    let (status, text) = match fault {
        Fault::Unavailable(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            format!("{label} cannot be used now. The server log says why."),
        ),
        Fault::Busy => (
            StatusCode::TOO_MANY_REQUESTS,
            "Too many sign-ins at once. Try again.".into(),
        ),
        Fault::NoRole => (
            StatusCode::FORBIDDEN,
            format!("Your account at {label} has no access to Zino."),
        ),
        Fault::State => (
            StatusCode::UNAUTHORIZED,
            "This sign-in is too old or was already used. Try again.".into(),
        ),
        _ => (
            StatusCode::UNAUTHORIZED,
            "Sign-in failed. The server log says why.".into(),
        ),
    };
    let mut response = auth::show(app, status, Some(&text));
    let cleared = HeaderValue::try_from(bind(port, "", 0)).expect("only ASCII");
    response.headers_mut().insert(header::SET_COOKIE, cleared);
    response
}
