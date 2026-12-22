//! Dataset changes through reviewed plans (ADR 0023).
//!
//! `serve` builds each preview from a fresh unprivileged reading and binds it
//! to the helper's grant. Apply re-reads, then the helper checks everything
//! again as root. Forms work without JavaScript.

use super::{App, Verifier, blank, refusal, token};
use crate::helper::{self, DatasetRequest, Grant, Payload, Reason, Unreachable};
use crate::host::Runner;
use crate::preview::{self, Work};
use crate::view::Outcome;
use axum::http::HeaderMap;

mod compare;
mod destructive;
mod forms;
mod keys;
mod restore;
mod review;
pub(super) use compare::compare;
pub(super) use destructive::preview_destructive;
pub(super) use forms::{
    changes, preview_clone, preview_create, preview_property, preview_snapshot,
};
pub(super) use keys::preview_key;
pub(super) use restore::preview_restore;
pub(super) use review::{apply, status};

fn session<R: Runner, V: Verifier>(app: &App<R, V>, headers: &HeaderMap) -> Option<String> {
    token(headers)
        .filter(|_| app.signed_in(headers))
        .map(str::to_owned)
}

/// A reviewed change waiting for Apply, with the grant it was planned under.
pub(super) struct Pending {
    grant: Grant,
    work: Work,
}

fn page(dataset: &str, heading: String) -> Outcome {
    Outcome {
        dataset: Some(dataset.into()),
        apply: "/changes/apply",
        state_title: "Effect",
        ..blank(dataset.split('/').next().unwrap_or(dataset), &heading)
    }
}

/// The helper's grant for `dataset`, or an explanation for the operator.
async fn access<R: Runner, V: Verifier>(app: &App<R, V>, dataset: &str) -> Result<Grant, String> {
    let Some(socket) = app.writes.get() else {
        return Err("serve runs with --read-only.".into());
    };
    let quoted = preview::quote(dataset);
    let start = format!("sudo zfsui helper --datasets {quoted}");
    match helper::call(socket, &DatasetRequest::scope()).await {
        Err(Unreachable::NotRunning) => Err(format!(
            "No helper is running for your account. To change this dataset, start `{start}` in a second terminal."
        )),
        Err(Unreachable::NoAnswer) => Err("The helper did not answer.".into()),
        Ok(r) if r.result == Err(Reason::UnsupportedVersion) => Err(format!(
            "The running helper cannot change datasets. Restart it from the same zfsui build with `{start}`."
        )),
        Ok(r) if r.read_only => Err(refusal(Reason::ReadOnly).into()),
        Ok(r) => match (r.result, r.evidence) {
            (Err(reason), _) => Err(refusal(reason).into()),
            (Ok(()), Payload::Scope(grants)) if grants.is_empty() => Err(format!(
                "The running helper allows only scrub and TRIM. Restart it with `{start}` to change this dataset."
            )),
            (Ok(()), Payload::Scope(grants)) => match helper::covering(&grants, dataset) {
                Some(grant) => Ok(grant.clone()),
                None => Err(format!(
                    "The running helper allows changes only in {} and {} descendants.",
                    grants
                        .iter()
                        .map(|grant| grant.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    if grants.len() == 1 { "its" } else { "their" }
                )),
            },
            _ => Err("The helper did not return its scope.".into()),
        },
    }
}
