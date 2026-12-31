//! The encryption key form on an encryption root's page.

use std::sync::Arc;

use super::review::review_granted;
use crate::preview;
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use zino_core::change::KeyAction;
use zino_core::query::Runner;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct KeyForm {
    pub(in crate::web) dataset: String,
    pub(in crate::web) action: KeyAction,
}

pub(in crate::web) async fn preview_key<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<KeyForm>,
) -> Response {
    if zino_core::dataset::DatasetName::parse(&form.dataset).is_none() {
        return (StatusCode::BAD_REQUEST, "Use an exact dataset name.\n").into_response();
    }
    let grant = match app
        .granted(&session.visit, &form.dataset, "Review encryption key")
        .await
    {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let planned =
        preview::keys::preview(&app.runner, &form.dataset, form.action, &grant.name).await;
    review_granted(&app, &session, &form.dataset, planned, None, Some(grant)).await
}
