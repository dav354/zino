//! Follow and stop the helper's work on files (ADR 0043).

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;

use crate::live;
use crate::locked;
use crate::messages::Kind;
use crate::preview::files;
use crate::view::Outcome;
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier};
use crate::workflow::Problem;
use zino_core::change::Job;
use zino_core::query::Runner;
use zino_helper::{
    self as helper, DatasetOp, DatasetRequest, Payload, StopJob, Unreachable, Write,
};

impl<R: Runner, V: Verifier> App<R, V> {
    /// The job at work on `dataset`, as last seen.
    pub(in crate::web) fn job(&self, dataset: &str) -> Option<Job> {
        let job = locked(&self.job);
        job.clone()
            .filter(|job| job.result.is_none() && job.work.dataset.name == dataset)
    }

    pub(super) fn show(&self, job: &Job) {
        let account = match &job.person {
            Some(name) => name.clone(),
            None if job.uid == self.account.uid => self.account.name.clone(),
            None => format!("uid {}", job.uid),
        };
        self.hub.job(job, &files::label(&job.work), account);
        *locked(&self.job) = Some(job.clone());
    }

    /// Show the helper's job in the task panel until it ends, also after a restart.
    pub async fn follow(self: Arc<Self>) {
        let Some(socket) = self.writes.get() else {
            return;
        };
        let _one = self.following.lock().await;
        // A helper that starts later may still have one.
        let mut running = true;
        loop {
            match helper::call(socket, &DatasetRequest::job())
                .await
                .map(|r| r.evidence)
            {
                Ok(Payload::Job(Some(job))) => {
                    running = job.result.is_none();
                    // The page that follows the news must not show the reading from before.
                    if !running {
                        self.forget().await;
                    }
                    self.show(&job);
                }
                Ok(_) => running = false,
                // The work goes on without a helper; ask the next one.
                Err(_) => {}
            }
            if !running {
                return;
            }
            tokio::time::sleep(live::BUSY).await;
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct StopForm {
    dataset: String,
    id: u64,
}

/// Ask the helper to stop the job shown on the page of `dataset`.
pub(in crate::web) async fn stop<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<StopForm>,
) -> Result<Response, Response> {
    let (visit, dataset) = (&session.visit, form.dataset.as_str());
    let grant = app.granted(visit, dataset, "Stop").await?;
    let mut outcome = Outcome::dataset(dataset, "Stop");
    outcome.step = None;
    let stopped = match app.job(dataset).filter(|job| job.id == form.id) {
        None => Err(Problem::JobEnded),
        Some(job) => {
            let op = DatasetOp::StopJob(StopJob {
                id: job.id,
                dataset: job.work.dataset,
            });
            let request = DatasetRequest::new(grant, op).by(visit.name());
            match helper::call(&session.socket, &request).await {
                Ok(reply) => {
                    let refused = |reason| Problem::Helper(reason, reply.native);
                    reply.result.map_err(refused)
                }
                Err(Unreachable::NotRunning) => Err(Problem::NotRunning),
                Err(Unreachable::NoAnswer) => Err(Problem::UnknownOutcome),
            }
        }
    };
    if let Err(problem) = stopped {
        let refused = app.refuse(visit, outcome, &problem, Kind::Files, dataset);
        return Err(refused.await);
    }
    outcome.heading = "Stopping".into();
    outcome.message = Some("The task panel shows when the work has stopped.".into());
    Ok(app.outcome(visit, StatusCode::OK, outcome).await)
}
