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

impl DestructiveForm {
    /// The chosen action, or the answer to a form that names no valid target.
    pub(in crate::web) fn action(self) -> Result<DestructiveAction, Response> {
        let action = match (self.action, self.recursive) {
            (Action::DestroyDataset, false) => Some(DestructiveAction::Dataset(self.name)),
            (Action::DestroySnapshot, recursive) => Some(DestructiveAction::Snapshots {
                name: self.name,
                recursive,
            }),
            (Action::Rollback, false) => Some(DestructiveAction::Rollback(self.name)),
            _ => None,
        };
        action.filter(|a| a.dataset().is_some()).ok_or_else(|| {
            let text = "Invalid dataset or snapshot target.\n";
            (StatusCode::BAD_REQUEST, text).into_response()
        })
    }
}

pub(in crate::web) async fn preview_destructive<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<DestructiveForm>,
) -> Response {
    let action = match form.action() {
        Ok(action) => action,
        Err(invalid) => return invalid,
    };
    let dataset = action.dataset().unwrap_or_default();
    let grant = match app.granted(session.shape, dataset, action.label()).await {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let planned = preview::destructive::preview(&app.runner, &action, &grant.name).await;
    review_granted(&app, &session, dataset, planned, None, Some(grant)).await
}
