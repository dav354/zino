use super::{access, page, review::review_granted, session};
use crate::change::KeyAction;
use crate::host::Runner;
use crate::preview;
use crate::web::{App, Verifier, unauthenticated};
use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct KeyForm {
    dataset: String,
    action: KeyAction,
}

pub(in crate::web) async fn preview_key<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(form): Form<KeyForm>,
) -> Response {
    let Some(session) = session(&app, &headers) else {
        return unauthenticated();
    };
    if app.writes.get().is_none() {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    }
    if crate::dataset::DatasetName::parse(&form.dataset).is_none() {
        return (StatusCode::BAD_REQUEST, "Use an exact dataset name.\n").into_response();
    }
    let grant = match access(&app, &form.dataset).await {
        Ok(grant) => grant,
        Err(note) => {
            let mut outcome = page(&form.dataset, "Review encryption key".into());
            outcome.problem = Some(note);
            return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
        }
    };
    let planned =
        preview::keys::preview(&app.runner, &form.dataset, form.action, &grant.name).await;
    review_granted(&app, &session, &form.dataset, planned, None, Some(grant)).await
}
