//! Plain-form, read-only snapshot comparison through the dataset helper.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::messages::Kind;
use crate::view::Outcome;
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier};
use crate::workflow::{Access, Problem};
use zino_core::dataset::Compare;
use zino_core::query::Runner;
use zino_core::reason::Reason;
use zino_helper::{self as helper, DatasetOp, DatasetRequest, Payload};

pub(in crate::web) async fn compare<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(mut input): ValidForm<Compare>,
) -> Response {
    input.to = input.to.filter(|value| !value.is_empty());
    let Some(dataset) = input.dataset().map(str::to_owned) else {
        return (
            StatusCode::BAD_REQUEST,
            "Choose two different snapshots of one filesystem or compare with its live dataset.\n",
        )
            .into_response();
    };
    let heading = format!(
        "Compare {} with {}",
        input.from,
        input.to.as_deref().unwrap_or("the live dataset")
    );
    let grant = match app.granted(&session.visit, &dataset, heading.clone()).await {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let mut outcome = Outcome::dataset(&dataset, heading);
    let request = DatasetRequest::new(grant, DatasetOp::Compare(input));
    let problem = match helper::call(&session.socket, &request).await {
        Ok(reply) => match (reply.result, reply.evidence) {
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
                return app.outcome(&session.visit, StatusCode::OK, outcome).await;
            }
            (Err(reason), _) => Problem::Helper(reason, None),
            _ => Problem::Helper(Reason::BadRequest, None),
        },
        Err(_) => Problem::Access(Access::NoAnswer),
    };
    app.refuse(&session.visit, outcome, &problem, Kind::Compare, &dataset)
        .await
}
