//! Ask the helper to inspect the two paths before storing a reviewed restore.

use super::{access, page, review::review_granted, session};
use crate::dataset::RestoreInput;
use crate::helper::{self, DatasetOp, DatasetRequest, Grant, Payload};
use crate::host::Runner;
use crate::preview::{Refusal, Refused, Work};
use crate::web::{App, Verifier, refusal, unauthenticated};
use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode};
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
    headers: HeaderMap,
    Form(input): Form<RestoreInput>,
) -> Response {
    let Some(session) = session(&app, &headers) else {
        return unauthenticated();
    };
    let Some(socket) = app.writes.get() else {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    };
    let Some(dataset) = input.names().map(|names| names.dataset.to_owned()) else {
        return (StatusCode::BAD_REQUEST, "Use a path relative to the snapshot and one target filename. Do not use absolute paths or dot components. Nothing was planned.\n").into_response();
    };
    let grant = match access(&app, &dataset).await {
        Ok(grant) => grant,
        Err(note) => {
            let mut outcome = page(&dataset, "Review file restore".into());
            outcome.problem = Some(note);
            return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
        }
    };
    let planned = inspect(socket, &grant, input).await;
    review_granted(&app, &session, &dataset, planned, None, Some(grant)).await
}
