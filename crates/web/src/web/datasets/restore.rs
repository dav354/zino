//! The file restore form: the helper inspects both paths before a plan is stored.

use super::review::review_granted;
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier};
use crate::workflow::datasets::inspect_restore;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;
use zino_core::dataset::RestoreInput;
use zino_core::query::Runner;

pub(in crate::web) async fn preview_restore<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(input): ValidForm<RestoreInput>,
) -> Response {
    let Some(dataset) = input.names().map(|names| names.dataset.to_owned()) else {
        return (StatusCode::BAD_REQUEST, "Use a path relative to the snapshot and one target filename. Do not use absolute paths or dot components. Nothing was planned.\n").into_response();
    };
    let grant = match app
        .granted(&session.visit, &dataset, "Review file restore")
        .await
    {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let planned = inspect_restore(&session.socket, &grant, input).await;
    review_granted(&app, &session, &dataset, planned, None, Some(grant)).await
}
