//! Plain forms for the typed destroy and rollback reviews.

use super::review::review_granted;
use crate::preview;
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier, checkbox};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use std::sync::Arc;
use zino_core::change::DestructiveAction;
use zino_core::query::Runner;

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
    let grant = match app.granted(&session.visit, dataset, action.label()).await {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let planned = preview::destructive::preview(&app.runner, &action, &grant.name).await;
    review_granted(&app, &session, dataset, planned, None, Some(grant)).await
}

/// Review the destruction of the snapshots ticked in the table, with the space they
/// free together.
pub(in crate::web) async fn preview_selection<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(fields): ValidForm<Vec<(String, String)>>,
) -> Response {
    let mut dataset = None;
    let mut chosen = Vec::new();
    for (field, value) in fields {
        match field.as_str() {
            "dataset" if dataset.is_none() => dataset = Some(value),
            "snapshot" => chosen.push(value),
            _ => return (StatusCode::BAD_REQUEST, "Invalid form. Nothing ran.\n").into_response(),
        }
    }
    let dataset = dataset.unwrap_or_default();
    let name = format!("{dataset}@{}", chosen.join(","));
    let action = match chosen.len() {
        1 => DestructiveAction::Snapshots {
            name,
            recursive: false,
        },
        _ => DestructiveAction::Selection(name),
    };
    if !chosen.is_empty() && action.dataset().is_none() {
        let text = "Invalid dataset or snapshot target.\n";
        return (StatusCode::BAD_REQUEST, text).into_response();
    }
    let grant = match app.granted(&session.visit, &dataset, action.label()).await {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let planned = match chosen.is_empty() {
        true => Err(preview::refuse(
            preview::Refused::Invalid,
            "Tick at least one snapshot. Nothing was planned.".into(),
        )),
        false => preview::destructive::preview(&app.runner, &action, &grant.name).await,
    };
    review_granted(&app, &session, &dataset, planned, None, Some(grant)).await
}
