//! Plain forms for the typed destroy and rollback reviews.

use super::{access, page, review::review_granted, session};
use crate::change::DestructiveAction;
use crate::host::Runner;
use crate::preview;
use crate::web::{App, Verifier, unauthenticated};
use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    DestroyDataset,
    DestroySnapshot,
    Rollback,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct DestructiveForm {
    action: Action,
    name: String,
    recursive: Option<String>,
}

pub(in crate::web) async fn preview_destructive<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(form): Form<DestructiveForm>,
) -> Response {
    let Some(session) = session(&app, &headers) else {
        return unauthenticated();
    };
    if app.writes.get().is_none() {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    }
    let invalid = || {
        (
            StatusCode::BAD_REQUEST,
            "Invalid dataset or snapshot target.\n",
        )
            .into_response()
    };
    let action = match (form.action, form.recursive.as_deref()) {
        (Action::DestroyDataset, None) => DestructiveAction::Dataset(form.name),
        (Action::DestroySnapshot, recursive @ (None | Some("on"))) => {
            DestructiveAction::Snapshots {
                name: form.name,
                recursive: recursive.is_some(),
            }
        }
        (Action::Rollback, None) => DestructiveAction::Rollback(form.name),
        _ => return invalid(),
    };
    let Some(dataset) = action.dataset() else {
        return invalid();
    };
    let grant = match access(&app, dataset).await {
        Ok(grant) => grant,
        Err(note) => {
            let mut outcome = page(dataset, action.label());
            outcome.problem = Some(note);
            return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
        }
    };
    let planned = preview::destructive::preview(&app.runner, &action, &grant.name).await;
    review_granted(&app, &session, dataset, planned, None, Some(grant)).await
}
