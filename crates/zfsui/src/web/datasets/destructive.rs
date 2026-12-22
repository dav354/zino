//! Plain forms for the typed destroy and rollback reviews.

use super::review::review_granted;
use crate::change::DestructiveAction;
use crate::host::Runner;
use crate::preview;
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier, checkbox};
use axum::extract::State;
use axum::http::StatusCode;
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
    #[serde(default, deserialize_with = "checkbox")]
    recursive: bool,
}

pub(in crate::web) async fn preview_destructive<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<DestructiveForm>,
) -> Response {
    let invalid = || {
        (
            StatusCode::BAD_REQUEST,
            "Invalid dataset or snapshot target.\n",
        )
            .into_response()
    };
    let action = match (form.action, form.recursive) {
        (Action::DestroyDataset, false) => DestructiveAction::Dataset(form.name),
        (Action::DestroySnapshot, recursive) => DestructiveAction::Snapshots {
            name: form.name,
            recursive,
        },
        (Action::Rollback, false) => DestructiveAction::Rollback(form.name),
        _ => return invalid(),
    };
    let Some(dataset) = action.dataset() else {
        return invalid();
    };
    let grant = match app.granted(dataset, action.label()).await {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let planned = preview::destructive::preview(&app.runner, &action, &grant.name).await;
    review_granted(&app, &session.token, dataset, planned, None, Some(grant)).await
}
