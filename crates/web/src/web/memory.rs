//! Pools and disks that were here before (ADR 0061): when Zino looks, where it keeps them, and
//! what a person says about a missing pool.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use futures_util::future;
use serde::Deserialize;

use super::auth::Administrator;
use super::{App, ValidForm, Verifier};
use crate::locked;
use crate::view::pool::paths;
use zino_core::discovery::{Topology, pool_status};
use zino_core::query::{Query, Runner};
use zino_core::seen::{Identity, Missing, Muted, Seen, Verdict};
use zino_core::zpool::{PoolSummary, parse_pools};
use zino_system::kept;
use zino_system::metrics::unix_now;

/// Between two looks without an open page. After a crash, a pool was last seen up to this long
/// before.
const LOOK: Duration = Duration::from_secs(3600);
/// Room for thousands of disks.
const MAX_FILE: u64 = 4 << 20;
/// Room for a pool with hundreds of failed disks.
const MAX_KEY: usize = 8 << 10;
const MAX_REASON: usize = 200;
const DAY: u64 = 86400;

impl<R: Runner, V: Verifier> App<R, V> {
    /// Continue what an earlier process kept in `file`, and keep it there from now on.
    pub fn recall(&self, file: PathBuf) {
        let kept = kept::load(&file, MAX_FILE).map_err(|error| error.to_string());
        let kept = kept.and_then(|text| text.map(|text| Seen::parse(&text)).transpose());
        match kept {
            Ok(Some(seen)) => *locked(&self.seen) = seen,
            Ok(None) => {}
            Err(error) => eprintln!(
                "zino: starting without a memory of former pools, {} is not usable: {error}",
                file.display()
            ),
        }
        let _ = self.seen_file.set(file);
    }

    /// Look at the pools until the process ends, whether or not a page is open.
    pub async fn remember(self: Arc<Self>) {
        loop {
            self.look().await;
            self.keep().await;
            tokio::time::sleep(LOOK).await;
        }
    }

    /// Only the two readings that `zpool` answers from the memory of the kernel, so that no disk
    /// wakes up for it.
    pub async fn look(&self) {
        let (list, status) = future::join(
            self.runner.run(Query::PoolList),
            self.runner.run(Query::PoolStatus),
        )
        .await;
        let Ok(pools) = parse_pools(list.capture(), Some(status.capture())) else {
            return;
        };
        let topology = pool_status(status.capture(), Some(&pools)).ok();
        let all = topology.iter().flat_map(|found| found.pools.values());
        let nodes = all.flat_map(paths).collect();
        self.note(&pools, topology.as_ref(), nodes).await;
    }

    /// Take in a reading of a page. Returns whether more than times changed.
    pub(super) async fn seen_now(
        &self,
        pools: &[PoolSummary],
        topology: Option<&Topology>,
    ) -> bool {
        let new = topology.map(|found| locked(&self.seen).unknown(found));
        self.note(pools, topology, new.unwrap_or_default()).await
    }

    async fn note(
        &self,
        pools: &[PoolSummary],
        topology: Option<&Topology>,
        nodes: Vec<String>,
    ) -> bool {
        let devices = match nodes.is_empty() {
            true => BTreeMap::new(),
            false => self.reader.devices(nodes).await,
        };
        let identities = devices.into_iter().map(|(path, device)| {
            let identity = Identity {
                model: device.model,
                serial: device.serial,
                bytes: device.bytes,
            };
            (path, identity)
        });
        let identities = identities.collect();
        locked(&self.seen).note(unix_now(), pools, topology, &identities)
    }

    /// Save the memory, if this run keeps a file. A failure is only logged; the next may succeed.
    pub async fn keep(&self) {
        let Some(file) = self.seen_file.get() else {
            return;
        };
        // An older state must never replace a newer one.
        let _turn = self.keeping.lock().await;
        let text = locked(&self.seen).text();
        let path = file.clone();
        let written = tokio::task::spawn_blocking(move || kept::save(&path, &text)).await;
        if let Err(error) = written.unwrap_or_else(|error| Err(error.into())) {
            report(file, &error);
        }
    }

    /// The pools that were here before. Nothing without a complete list of those that are.
    pub(super) fn missing(&self, pools: Option<&[PoolSummary]>) -> Vec<Missing> {
        pools.map_or_else(Vec::new, |pools| locked(&self.seen).missing(pools))
    }

    pub(super) fn seen(&self) -> Seen {
        locked(&self.seen).clone()
    }
}

fn report(file: &Path, error: &std::io::Error) {
    eprintln!(
        "zino: cannot save the memory of former pools in {}: {error}",
        file.display()
    );
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VerdictForm {
    guid: u64,
    verdict: Verdict,
}

/// Changes only the memory of Zino, so it needs neither a review nor the helper.
pub(super) async fn judge<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _: Administrator,
    ValidForm(form): ValidForm<VerdictForm>,
) -> Response {
    // Somebody else may have been faster; the dashboard shows what counts.
    if locked(&app.seen).judge(form.guid, form.verdict) {
        app.keep().await;
    }
    Redirect::to("/").into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MuteForm {
    key: String,
    days: u64,
    reason: String,
}

pub(super) async fn mute<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    Administrator(visit): Administrator,
    ValidForm(form): ValidForm<MuteForm>,
) -> Response {
    let reason = form.reason.trim();
    let valid = matches!(form.days, 1 | 7 | 30 | 90)
        && (1..=MAX_KEY).contains(&form.key.len())
        && reason.chars().count() <= MAX_REASON
        && !reason.chars().any(char::is_control);
    if !valid {
        return (StatusCode::BAD_REQUEST, "Invalid form. Nothing changed.\n").into_response();
    }
    let now = unix_now();
    let muted = Muted {
        until: now + form.days * DAY,
        by: visit.name().to_owned(),
        reason: reason.to_owned(),
    };
    locked(&app.seen).mute(now, form.key, muted);
    app.keep().await;
    Redirect::to("/").into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UnmuteForm {
    key: String,
}

pub(super) async fn unmute<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _: Administrator,
    ValidForm(form): ValidForm<UnmuteForm>,
) -> Response {
    locked(&app.seen).unmute(&form.key);
    app.keep().await;
    Redirect::to("/").into_response()
}
