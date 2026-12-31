//! Dataset changes through reviewed plans (ADR 0023).
//!
//! `serve` builds each preview from a fresh unprivileged reading and binds it
//! to the helper's grant. Apply re-reads, then the helper checks everything
//! again as root. Forms work without JavaScript.

use std::sync::Arc;

use super::{App, Verifier, Visit};
use crate::messages::{Kind, problem};
use crate::preview::Refused;
use crate::view::Outcome;
use crate::workflow::{Problem, datasets::access};
use axum::http::StatusCode;
use axum::response::Response;
use zino_core::query::Runner;
use zino_helper::Grant;

mod compare;
pub(super) mod destructive;
pub(super) mod forms;
mod job;
pub(super) mod keys;
mod restore;
pub(super) mod review;
mod sharing;
pub(super) use compare::compare;
pub(super) use destructive::{preview_destructive, preview_selection};
pub(super) use forms::{
    changes, create_form, mountpoint_commands, mountpoint_form, permissions_form, preview_clone,
    preview_create, preview_mountpoint, preview_permissions, preview_property, preview_rewrite,
    preview_snapshot, property_commands, property_form, snapshot_form,
};
pub(super) use job::stop;
pub(super) use keys::preview_key;
pub(super) use restore::{preview_restore, restore_form};
pub(super) use review::apply;

impl<R: Runner, V: Verifier> App<R, V> {
    /// The helper's grant for `dataset`, or the page that explains why there is none.
    async fn granted(
        self: &Arc<Self>,
        visit: &Visit,
        dataset: &str,
        heading: impl Into<String>,
    ) -> Result<Grant, Response> {
        match access(self.socket(), dataset).await {
            Ok(grant) => Ok(grant),
            Err(denied) => {
                let outcome = Outcome::dataset(dataset, heading);
                let problem = Problem::Access(denied);
                Err(self
                    .refuse(visit, outcome, &problem, Kind::Dataset, dataset)
                    .await)
            }
        }
    }

    /// The helper's grant for `dataset`, or a note for its page.
    pub(super) async fn access_note(&self, visit: &Visit, dataset: &str) -> Result<Grant, String> {
        visit.may_change()?;
        access(self.socket(), dataset)
            .await
            .map_err(|denied| problem::access(&denied, Kind::Dataset, dataset, self.start()))
    }
}

/// The HTTP status of a refused plan.
pub(in crate::web) fn status(kind: Refused) -> StatusCode {
    match kind {
        Refused::ReadFailed => StatusCode::BAD_GATEWAY,
        Refused::NotFound => StatusCode::NOT_FOUND,
        Refused::Invalid => StatusCode::BAD_REQUEST,
        Refused::Conflict => StatusCode::CONFLICT,
    }
}
