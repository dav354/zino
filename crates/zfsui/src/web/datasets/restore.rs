//! Ask the helper to inspect the two paths before storing a reviewed restore.

use super::review::review_granted;
use crate::dataset::RestoreInput;
use crate::helper::{self, DatasetOp, DatasetRequest, Grant, Payload};
use crate::host::Runner;
use crate::preview::{Refusal, Refused, Work};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier, refusal};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use std::path::Path;
use std::sync::Arc;

pub(super) async fn inspect(
    socket: &Path,
    grant: &Grant,
    input: RestoreInput,
) -> Result<Work, Refusal> {
    let fail = |kind, problem: &str| Refusal {
        kind,
        heading: "Review file restore".into(),
        problem: format!(
            "{} Nothing was planned.",
            problem.trim_end_matches(" Nothing ran.")
        ),
        state: Vec::new(),
    };
    let request = DatasetRequest::new(grant.clone(), DatasetOp::RestorePreview(input));
    if !helper::fits(&request) {
        return Err(fail(
            Refused::Invalid,
            "The file names do not fit in one helper request.",
        ));
    }
    let answer = helper::call(socket, &request).await.map_err(|_| {
        fail(
            Refused::ReadFailed,
            "The helper did not answer the restore preview.",
        )
    })?;
    match (answer.result, answer.evidence) {
        (Ok(()), Payload::RestoreReview(review)) => Ok(Work::Restore(review)),
        (Err(reason), _) => Err(fail(Refused::Conflict, refusal(reason))),
        _ => Err(fail(
            Refused::ReadFailed,
            "The helper did not return a restore preview.",
        )),
    }
}

pub(in crate::web) async fn preview_restore<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(input): ValidForm<RestoreInput>,
) -> Response {
    let Some(dataset) = input.names().map(|names| names.dataset.to_owned()) else {
        return (StatusCode::BAD_REQUEST, "Use a path relative to the snapshot and one target filename. Do not use absolute paths or dot components. Nothing was planned.\n").into_response();
    };
    let grant = match app.granted(&dataset, "Review file restore").await {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let planned = inspect(&session.socket, &grant, input).await;
    review_granted(&app, &session.token, &dataset, planned, None, Some(grant)).await
}
