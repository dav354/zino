//! The settings of Zino: read before each page, and one change at a time (ADR 0052).

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use super::{App, ValidForm, Verifier, checkbox, shape, sign_in};
use crate::messages::reason;
use crate::view::{self, Frame, Shape};
use zino_core::config::{Change, Key, Setting};
use zino_core::query::Runner;
use zino_core::reason::Reason;
use zino_helper::SettingsOp;

/// Read the settings of the person before a whole page, which then arrives as they want it.
pub(super) async fn prepare<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    // Nothing may hold up an Apply, whose page follows another one anyway.
    let whole = request.method() == Method::GET
        && shape(request.headers()) == Shape::Page
        && !["/static/", "/api/", "/tasks", "/settings"]
            .iter()
            .any(|other| path.starts_with(other));
    // The settings page reads them itself. This does not count as activity; the page itself does.
    let person = app
        .token(request.headers())
        .and_then(|token| app.session(token));
    if let Some(person) = person.filter(|_| whole) {
        app.settings().read(&person).await;
    }
    next.run(request).await
}

pub(super) async fn settings_page<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    show(&app, &headers, &uri, StatusCode::OK, None).await
}

async fn show<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    headers: &HeaderMap,
    uri: &Uri,
    status: StatusCode,
    problem: Option<(Reason, &'static str)>,
) -> Response {
    let Some(visit) = app.visit(headers) else {
        return sign_in(headers);
    };
    let (found, panel) = app.around(&visit).await;
    let known = app.settings().read(&visit.person).await;
    let path = uri.path().trim_end_matches("/change").into();
    let frame = Frame::new(&found, app.site(&visit), path, "Settings".into(), panel);
    let writes = app.writes.get().is_some();
    let member = &visit.person;
    let place = app.settings().place(member);
    view::settings::settings(
        &found,
        frame,
        status,
        &known,
        (member, &place),
        writes,
        problem,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Choice {
    key: Key,
    #[serde(default)]
    value: String,
    /// The version of the file on the page; empty if there was none.
    seen: String,
    #[serde(default, deserialize_with = "checkbox")]
    reset: bool,
}

/// Open to those who may only look: it changes only how Zino looks for them.
pub(super) async fn change<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    uri: Uri,
    ValidForm(form): ValidForm<Choice>,
) -> Response {
    let Some(visit) = app.visit(&headers) else {
        return sign_in(&headers);
    };
    let change = match form.reset {
        true => Some(Change::Reset(form.key)),
        false => Setting::named(form.key, &form.value).map(Change::Set),
    };
    let Some(change) = change else {
        return (StatusCode::BAD_REQUEST, "Invalid form. Nothing ran.\n").into_response();
    };
    let saved = match app.writes.get() {
        Some(_) => {
            let seen = Some(form.seen).filter(|seen| !seen.is_empty());
            let op = SettingsOp::Save { seen, change };
            app.settings().save(&visit.person, op).await
        }
        None => Err(Reason::ReadOnly),
    };
    match saved {
        Ok(()) => Redirect::to("/settings").into_response(),
        Err(refused) => {
            let problem = (refused, reason(refused, visit.person.settings()));
            show(&app, &headers, &uri, StatusCode::CONFLICT, Some(problem)).await
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Mark {
    name: String,
    #[serde(deserialize_with = "checkbox")]
    favorite: bool,
    /// What the page searched for, to find the same rows again.
    #[serde(default)]
    search: String,
}

/// Mark one module parameter or take its mark away, and leave the other marks as they are now.
pub(super) async fn mark<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    ValidForm(form): ValidForm<Mark>,
) -> Response {
    let Some(visit) = app.visit(&headers) else {
        return sign_in(&headers);
    };
    let known = app.settings().read(&visit.person).await;
    let saved = match (app.writes.get(), known.person) {
        (None, _) => Err(Reason::ReadOnly),
        (_, Err(refused)) => Err(refused),
        (_, Ok(own)) => {
            let mut names = known.settings.favorites.0;
            names.retain(|name| *name != form.name);
            if form.favorite {
                names.push(form.name);
            }
            let Some(setting) = Setting::favorites(names) else {
                return (StatusCode::BAD_REQUEST, "Invalid form. Nothing ran.\n").into_response();
            };
            let change = Change::Set(setting);
            let seen = own.version;
            let op = SettingsOp::Save { seen, change };
            app.settings().save(&visit.person, op).await
        }
    };
    match saved {
        Ok(()) if form.search.is_empty() => Redirect::to("/host").into_response(),
        Ok(()) => Redirect::to(&view::href("/host?search=", &form.search)).into_response(),
        Err(refused) => {
            let problem = (refused, reason(refused, visit.person.settings()));
            let uri = Uri::from_static("/settings");
            show(&app, &headers, &uri, StatusCode::CONFLICT, Some(problem)).await
        }
    }
}
