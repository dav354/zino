//! Plain-form, read-only snapshot comparison through the dataset helper.

use super::{access, page};
use crate::dataset::Compare;
use crate::helper::{self, DatasetOp, DatasetRequest, Payload, Reason};
use crate::host::Runner;
use crate::web::{App, Verifier, refusal, unauthenticated};
use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

pub(in crate::web) async fn compare<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(mut input): Form<Compare>,
) -> Response {
    if !app.signed_in(&headers) {
        return unauthenticated();
    }
    let Some(socket) = app.writes.get() else {
        return (
            StatusCode::FORBIDDEN,
            "Snapshot comparisons require the dataset helper.\n",
        )
            .into_response();
    };
    input.to = input.to.filter(|value| !value.is_empty());
    let Some(dataset) = input.dataset().map(str::to_owned) else {
        return (
            StatusCode::BAD_REQUEST,
            "Choose two different snapshots of one filesystem or compare with its live dataset.\n",
        )
            .into_response();
    };
    let mut outcome = page(
        &dataset,
        format!(
            "Compare {} with {}",
            input.from,
            input.to.as_deref().unwrap_or("the live dataset")
        ),
    );
    let grant = match access(&app, &dataset).await {
        Ok(grant) => grant,
        Err(note) => {
            outcome.problem = Some(note);
            return app.outcome(StatusCode::SERVICE_UNAVAILABLE, outcome).await;
        }
    };
    let request = DatasetRequest::new(grant, DatasetOp::Compare(input));
    let status = match helper::call(socket, &request).await {
        Ok(reply) => {
            match (reply.result, reply.evidence) {
                (Ok(()), Payload::Comparison(changes)) => {
                    outcome.state_title = "Changed paths";
                    outcome.message = Some(match changes.total {
                        0 => "No changed paths.".into(),
                        total if total > changes.entries.len() => format!(
                            "Showing {} of {total} changed paths. The result is truncated.",
                            changes.entries.len()
                        ),
                        total => format!("Changed paths: {total}."),
                    });
                    outcome.state = changes.entries.iter().map(|entry| entry.label()).collect();
                    StatusCode::OK
                }
                (Err(reason), _) => {
                    outcome.problem = Some(match reason {
                    Reason::Unsupported => "Compare snapshots on a mounted filesystem.",
                    Reason::Stale => "The filesystem or its snapshots changed. Refresh and compare again.",
                    Reason::StatusFailed => "Could not read the native comparison.",
                    Reason::TimedOut => "The native comparison took too long. Choose closer snapshots.",
                    other => refusal(other),
                }.into());
                    StatusCode::CONFLICT
                }
                _ => {
                    outcome.problem = Some("The helper did not return a comparison.".into());
                    StatusCode::BAD_GATEWAY
                }
            }
        }
        Err(_) => {
            outcome.problem = Some("The helper did not answer the comparison.".into());
            StatusCode::SERVICE_UNAVAILABLE
        }
    };
    app.outcome(status, outcome).await
}
