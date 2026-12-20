//! Snapshot and property changes through reviewed plans (ADR 0023).
//!
//! `serve` builds each preview from a fresh unprivileged reading and binds it
//! to the helper's grant. Apply re-reads, then the helper checks everything
//! again as root. Forms work without JavaScript.

use std::collections::BTreeMap;

use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tokio::time::Instant;

use super::{App, PLAN_LIFETIME, Verifier, blank, iec, refusal, rfc3339, token, unauthenticated};
use crate::change::{PropertyChange, Row, Setting, Snapshot, in_subtree};
use crate::dataset;
use crate::discovery::{Discovery, pool_features};
use crate::helper::{self, DatasetRequest, Grant, Reason, Unreachable};
use crate::host::{Query, Runner, ZFS};
use crate::view::{Changes, Outcome, source};

/// A reviewed change waiting for Apply: single-use and bound to its session.
pub(super) struct Pending {
    session: String,
    created: Instant,
    grant: Grant,
    work: Work,
}

#[derive(Clone)]
enum Work {
    Snapshot(Snapshot),
    Property(PropertyChange),
}

impl Work {
    fn dataset(&self) -> &str {
        match self {
            Self::Snapshot(plan) => &plan.dataset,
            Self::Property(plan) => &plan.dataset,
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Snapshot(plan) if plan.recursive => {
                format!("snapshot {}@{} and descendants", plan.dataset, plan.name)
            }
            Self::Snapshot(plan) => format!("snapshot {}@{}", plan.dataset, plan.name),
            Self::Property(plan) => match &plan.value {
                Some(v) => format!("set {}={v} on {}", plan.setting.name(), plan.dataset),
                None => format!("inherit {} on {}", plan.setting.name(), plan.dataset),
            },
        }
    }

    fn request(&self, grant: &Grant) -> DatasetRequest {
        match self {
            Self::Snapshot(plan) => DatasetRequest::snapshot(grant.clone(), plan.clone()),
            Self::Property(plan) => DatasetRequest::property(grant.clone(), plan.clone()),
        }
    }

    fn args(&self) -> Vec<String> {
        match self {
            Self::Snapshot(plan) => plan.args(),
            Self::Property(plan) => plan.args(),
        }
    }
}

fn page(dataset: &str, heading: String) -> Outcome {
    Outcome {
        dataset: Some(dataset.into()),
        apply: "/changes/apply",
        state_title: "Effect",
        ..blank(dataset.split('/').next().unwrap_or(dataset), &heading)
    }
}

/// Display argv as a shell line; names may contain spaces.
fn shell(args: &[String]) -> String {
    std::iter::once(ZFS)
        .chain(args.iter().map(String::as_str))
        .map(|a| {
            if a.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/@=_-.:".contains(&b))
            {
                a.to_owned()
            } else {
                format!("'{a}'")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The helper's grant for `dataset`, or an explanation for the operator.
async fn access<R: Runner, V: Verifier>(app: &App<R, V>, dataset: &str) -> Result<Grant, String> {
    let Some(socket) = app.writes.get() else {
        return Err("serve runs with --read-only.".into());
    };
    let quoted = shell(&[dataset.to_owned()]);
    let quoted = quoted.trim_start_matches(ZFS).trim_start();
    let start = format!("sudo zfsui helper --datasets {quoted}");
    match helper::call(socket, &DatasetRequest::scope()).await {
        Err(Unreachable::NotRunning) => Err(format!(
            "No helper is running for your account. To change this dataset, start `{start}` in a second terminal."
        )),
        Err(Unreachable::NoAnswer) => Err("The helper did not answer.".into()),
        Ok(r) if r.reason == Some(Reason::UnsupportedVersion) => Err(format!(
            "The running helper cannot change datasets. Restart it from the same zfsui build with `{start}`."
        )),
        Ok(r) if r.read_only => Err(refusal(Reason::ReadOnly).into()),
        Ok(r) => match (r.reason, r.scope) {
            (Some(reason), _) => Err(refusal(reason).into()),
            (None, None) => Err(format!(
                "The running helper allows only scrub and TRIM. Restart it with `{start}` to change this dataset."
            )),
            (None, Some(grant)) if in_subtree(dataset, &grant.name) => Ok(grant),
            (None, Some(grant)) => Err(format!(
                "The running helper allows changes only in {} and its descendants.",
                grant.name
            )),
        },
    }
}

/// The forms for a dataset page in writable mode.
pub(super) async fn changes<R: Runner, V: Verifier>(
    app: &App<R, V>,
    found: &Discovery,
    name: &str,
) -> Option<Changes> {
    let volume = matches!(
        found.datasets.as_ref().ok()?.get(name)?.kind,
        dataset::DatasetKind::Volume { .. }
    );
    let (allowed, note) = match access(app, name).await {
        Ok(grant) => (
            true,
            format!(
                "The helper allows snapshots and property changes in {} and its descendants.",
                grant.name
            ),
        ),
        Err(note) => (false, note),
    };
    let settings = crate::change::SETTINGS
        .into_iter()
        .filter(|s| !volume || matches!(s, Setting::Compression | Setting::Reservation))
        .map(Setting::name)
        .collect();
    Some(Changes {
        note,
        allowed,
        dataset: name.into(),
        settings,
    })
}

fn session<R: Runner, V: Verifier>(app: &App<R, V>, headers: &HeaderMap) -> Option<String> {
    token(headers)
        .filter(|_| app.signed_in(headers))
        .map(str::to_owned)
}

#[derive(Deserialize)]
pub(super) struct SnapshotForm {
    dataset: String,
    name: String,
    recursive: Option<String>,
}

pub(super) async fn preview_snapshot<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(form): Form<SnapshotForm>,
) -> Response {
    let Some(session) = session(&app, &headers) else {
        return unauthenticated();
    };
    if app.writes.get().is_none() {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    }
    let recursive = match form.recursive.as_deref() {
        None => false,
        Some("on") => true,
        Some(_) => return (StatusCode::BAD_REQUEST, "Invalid form.\n").into_response(),
    };
    let work = |plan| Work::Snapshot(plan);
    let planned = plan_snapshot(&app, &form.dataset, recursive, &form.name)
        .await
        .map(work);
    review(&app, &session, &form.dataset, planned).await
}

#[derive(Deserialize)]
pub(super) struct PropertyForm {
    dataset: String,
    property: String,
    action: String,
    #[serde(default)]
    value: String,
}

pub(super) async fn preview_property<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(form): Form<PropertyForm>,
) -> Response {
    let Some(session) = session(&app, &headers) else {
        return unauthenticated();
    };
    if app.writes.get().is_none() {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    }
    let Some(setting) = Setting::parse(&form.property) else {
        return (StatusCode::BAD_REQUEST, "Unknown property.\n").into_response();
    };
    let value = match form.action.as_str() {
        "set" => Some(form.value.as_str()),
        "inherit" => None,
        _ => return (StatusCode::BAD_REQUEST, "Invalid form.\n").into_response(),
    };
    let planned = plan_property(&app, &form.dataset, setting, value)
        .await
        .map(Work::Property);
    review(&app, &session, &form.dataset, planned).await
}

/// Why a plan could not be made: the status and a sentence for the operator.
type Refused = (StatusCode, String);

async fn plan_snapshot<R: Runner, V: Verifier>(
    app: &App<R, V>,
    dataset: &str,
    recursive: bool,
    name: &str,
) -> Result<Snapshot, Refused> {
    let listed = dataset::list(app.runner.run(Query::DatasetList).await.capture())
        .map_err(|e| (StatusCode::BAD_GATEWAY, read_failed("datasets", e)))?;
    if !listed.contains_key(dataset) {
        return Err(missing(dataset));
    }
    let plan = Snapshot::plan(&listed, dataset, recursive, name).ok_or((
        StatusCode::BAD_REQUEST,
        "A snapshot name uses letters, digits, spaces and _-.: only, does not start with -, and keeps every full name within 255 characters.".into(),
    ))?;
    let query = if recursive {
        Query::SnapshotTree(dataset.into())
    } else {
        Query::Snapshots(dataset.into())
    };
    let existing = dataset::snapshots(app.runner.run(query).await.capture(), dataset, recursive)
        .map_err(|e| (StatusCode::BAD_GATEWAY, read_failed("snapshots", e)))?;
    let taken: Vec<_> = plan
        .names()
        .into_iter()
        .filter(|n| existing.contains_key(n))
        .collect();
    if !taken.is_empty() {
        return Err((
            StatusCode::CONFLICT,
            format!("Already exists: {}. Nothing was planned.", taken.join(", ")),
        ));
    }
    Ok(plan)
}

async fn plan_property<R: Runner, V: Verifier>(
    app: &App<R, V>,
    dataset: &str,
    setting: Setting,
    value: Option<&str>,
) -> Result<PropertyChange, Refused> {
    let bad = |text: String| (StatusCode::BAD_REQUEST, text);
    match value {
        Some(v) if setting.canonical(v).is_none() => {
            return Err(bad(format!(
                "{v:?} is not a supported value for {}.",
                setting.name()
            )));
        }
        None if !setting.inheritable() => {
            return Err(bad(format!(
                "{} is cleared with none, never inherited.",
                setting.name()
            )));
        }
        _ => {}
    }
    let settable =
        dataset::settable(app.runner.run(Query::Settable).await.capture()).map_err(|e| {
            (
                StatusCode::BAD_GATEWAY,
                read_failed("dataset properties", e),
            )
        })?;
    if !settable.contains_key(dataset) {
        return Err(missing(dataset));
    }
    let plan = PropertyChange::plan(&settable, dataset, setting, value).ok_or_else(|| {
        bad(format!(
            "{} does not apply to this dataset type.",
            setting.name()
        ))
    })?;
    let conflict = |text: &str| (StatusCode::CONFLICT, text.to_owned());
    if plan.ambiguous() {
        return Err(conflict(
            "A received or temporary value affects this property. zfsui does not guess the outcome. Nothing was planned.",
        ));
    }
    if !plan.changes() {
        return Err(conflict(
            "The dataset already has this value and source. Nothing was planned.",
        ));
    }
    Ok(plan)
}

fn missing(dataset: &str) -> Refused {
    (
        StatusCode::NOT_FOUND,
        format!("Dataset {dataset} is not in the current reading. Nothing was planned."),
    )
}

fn read_failed(what: &str, error: crate::zpool::ReadError) -> String {
    format!(
        "Could not read {what}: {}. Nothing was planned.",
        crate::view::describe(error)
    )
}

/// Pool checks that need the grant: features, read-only import, first use.
async fn pool_notes<R: Runner, V: Verifier>(
    app: &App<R, V>,
    grant: &Grant,
    work: &Work,
) -> Result<Vec<String>, Refused> {
    let Work::Property(plan) = work else {
        return Ok(Vec::new());
    };
    let features = pool_features(app.runner.run(Query::PoolFeatures).await.capture(), None)
        .map_err(|e| (StatusCode::BAD_GATEWAY, read_failed("pool features", e)))?;
    let pool = grant
        .pool_guid
        .parse()
        .ok()
        .and_then(|g: u64| features.get(&g))
        .ok_or((StatusCode::CONFLICT, refusal(Reason::ScopeChanged).into()))?;
    if pool.readonly.as_deref() != Some("off") {
        return Err((
            StatusCode::CONFLICT,
            "The pool is imported read-only. Nothing was planned.".into(),
        ));
    }
    let feature = plan.value.as_deref().and_then(|v| plan.setting.feature(v));
    match feature.map(|f| (f, pool.flags.get(f).map(String::as_str))) {
        Some((f, None | Some("disabled"))) => Err((
            StatusCode::CONFLICT,
            format!(
                "The pool feature {f} is not enabled. zfsui never enables features. Nothing was planned."
            ),
        )),
        Some((f, Some("enabled"))) => Ok(vec![format!(
            "This first use activates the enabled pool feature {f}. Older OpenZFS releases may then refuse to import the pool read-write."
        )]),
        _ => Ok(Vec::new()),
    }
}

/// Check access and size, store the plan and show it.
async fn review<R: Runner, V: Verifier>(
    app: &App<R, V>,
    session: &str,
    dataset: &str,
    planned: Result<Work, Refused>,
) -> Response {
    let heading = match &planned {
        Ok(work) => format!("Review: {}", work.label()),
        Err(_) => "Review".into(),
    };
    let mut outcome = page(dataset, heading);
    let fail = |mut outcome: Outcome, (status, problem): Refused| async move {
        outcome.problem = Some(problem);
        app.outcome(status, outcome).await
    };
    let work = match planned {
        Ok(work) => work,
        Err(refused) => return fail(outcome, refused).await,
    };
    let grant = match access(app, dataset).await {
        Ok(grant) => grant,
        Err(note) => return fail(outcome, (StatusCode::SERVICE_UNAVAILABLE, note)).await,
    };
    let notes = match pool_notes(app, &grant, &work).await {
        Ok(notes) => notes,
        Err(refused) => return fail(outcome, refused).await,
    };
    if !helper::fits(&work.request(&grant)) {
        let problem = "The plan names too many datasets for one request. Snapshot a smaller subtree. Nothing was planned.";
        return fail(outcome, (StatusCode::PAYLOAD_TOO_LARGE, problem.into())).await;
    }
    outcome.state = effect(&work);
    outcome.message = Some(
        std::iter::once(explain(&work))
            .chain(notes)
            .collect::<Vec<_>>()
            .join(" "),
    );
    outcome.command = Some(shell(&work.args()));
    let id = crate::session::random_token().ok();
    if let Some(id) = &id {
        let mut pending = app.changes.lock().unwrap_or_else(|p| p.into_inner());
        pending.retain(|_, p| p.created.elapsed() < PLAN_LIFETIME);
        pending.insert(
            id.clone(),
            Pending {
                session: session.into(),
                created: Instant::now(),
                grant,
                work,
            },
        );
    }
    outcome.plan = id;
    if outcome.plan.is_none() {
        let problem = "Could not create a plan. Nothing was planned.";
        return fail(outcome, (StatusCode::INTERNAL_SERVER_ERROR, problem.into())).await;
    }
    app.outcome(StatusCode::OK, outcome).await
}

fn shown(setting: Setting, row: &Row) -> String {
    let value = match setting {
        Setting::Quota | Setting::Reservation if row.value == "0" => "none".into(),
        Setting::Quota | Setting::Reservation | Setting::Recordsize => row
            .value
            .parse()
            .map_or(row.value.clone(), |n| format!("{} ({n} bytes)", iec(n))),
        _ => row.value.clone(),
    };
    format!("{value} ({})", source(&row.source))
}

/// One line per dataset the change touches or depends on.
fn effect(work: &Work) -> Vec<String> {
    match work {
        Work::Snapshot(plan) => plan.names(),
        Work::Property(plan) => {
            let setting = plan.setting;
            let mut lines = Vec::new();
            if let Some(target) = plan.target() {
                let (value, source) = plan.expected();
                let after = Row {
                    value: value.unwrap_or_else(|| "the default value".into()),
                    source,
                    ..target.clone()
                };
                lines.push(format!(
                    "{}: {} → {}",
                    plan.dataset,
                    shown(setting, target),
                    shown(setting, &after)
                ));
            }
            let affected = plan.affected();
            for row in plan
                .rows
                .iter()
                .filter(|r| r.name != plan.dataset && in_subtree(&r.name, &plan.dataset))
            {
                let note = if affected.contains(&row) {
                    "follows the change"
                } else if setting.inheritable() {
                    "unchanged, keeps its own value"
                } else {
                    "unchanged"
                };
                lines.push(format!("{}: {}, {note}", row.name, shown(setting, row)));
            }
            lines
        }
    }
}

fn explain(work: &Work) -> String {
    match work {
        Work::Snapshot(_) => "Snapshots keep the blocks that later writes replace or delete, so their space grows as the data changes. One native command creates all of them or none.".into(),
        Work::Property(plan) => {
            let effect = match plan.setting {
                Setting::Compression => {
                    "Only data written afterwards uses the new compression; existing blocks are not recompressed."
                }
                Setting::Atime => "Controls whether reads update file access times.",
                Setting::Recordsize => {
                    "Applies to files created afterwards; existing files keep their record size."
                }
                Setting::Quota => {
                    "A hard limit on the space this dataset, its descendants and their snapshots can use. Writes fail once it is reached."
                }
                Setting::Reservation => {
                    "Guarantees space to this dataset and its descendants. It counts against the pool and ancestor quotas, and differs from refreservation."
                }
            };
            match plan.value.as_deref() {
                Some("none") => format!(
                    "{effect} none removes it; OpenZFS then reports a local value of 0."
                ),
                _ => effect.into(),
            }
        }
    }
}

#[derive(Deserialize)]
pub(super) struct ApplyForm {
    plan: String,
}

pub(super) async fn apply<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(form): Form<ApplyForm>,
) -> Response {
    let Some(session) = session(&app, &headers) else {
        return unauthenticated();
    };
    let Some(socket) = app.writes.get() else {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    };
    // Taking it under the lock makes every plan single-use, even across tabs.
    let pending = {
        let mut pending = app.changes.lock().unwrap_or_else(|p| p.into_inner());
        match pending.get(&form.plan) {
            Some(p) if p.session == session => pending.remove(&form.plan),
            _ => None,
        }
    };
    let Some(pending) = pending else {
        let mut outcome = blank("", "Plan not available");
        outcome.problem = Some(
            "This plan was already applied, belongs to another session or no longer exists. Nothing ran."
                .into(),
        );
        return app.outcome(StatusCode::GONE, outcome).await;
    };
    let work = pending.work;
    let dataset = work.dataset().to_owned();
    let mut outcome = page(&dataset, work.label());
    if pending.created.elapsed() >= PLAN_LIFETIME {
        outcome.problem = Some("The preview is older than two minutes. Nothing ran.".into());
        return app.outcome(StatusCode::CONFLICT, outcome).await;
    }
    // The same checks as the preview; any difference means a fresh review.
    let again = match &work {
        Work::Snapshot(plan) => plan_snapshot(&app, &dataset, plan.recursive, &plan.name)
            .await
            .map(Work::Snapshot),
        Work::Property(plan) => plan_property(&app, &dataset, plan.setting, plan.value.as_deref())
            .await
            .map(Work::Property),
    };
    let same = match (&again, &work) {
        (Ok(Work::Snapshot(a)), Work::Snapshot(b)) => a == b,
        (Ok(Work::Property(a)), Work::Property(b)) => a == b,
        _ => false,
    };
    if !same {
        outcome.problem = Some(match again {
            Err((_, problem)) => problem.replace("Nothing was planned.", "Nothing ran."),
            Ok(_) => "The dataset changed after the preview. Nothing ran. Review it again.".into(),
        });
        return app.outcome(StatusCode::CONFLICT, outcome).await;
    }
    let answer = helper::call(socket, &work.request(&pending.grant)).await;
    // The next page must not show the reading from before the change.
    *app.reading.lock().await = None;
    let status = match answer {
        Ok(response) => {
            if let (Some(created), Work::Snapshot(plan)) = (&response.created, &work) {
                outcome.state_title = "Snapshots found afterwards";
                outcome.state = created_lines(&plan.names(), created);
            }
            if let (Some(rows), Work::Property(plan)) = (&response.rows, &work) {
                outcome.state_title = "Read afterwards";
                outcome.state = rows
                    .iter()
                    .filter(|r| in_subtree(&r.name, &plan.dataset))
                    .map(|r| format!("{}: {}", r.name, shown(plan.setting, r)))
                    .collect();
            }
            match response.reason {
                None => {
                    outcome.heading = format!("Done: {}", work.label());
                    outcome.message =
                        Some("The helper ran the command and read the result back.".into());
                    StatusCode::OK
                }
                Some(reason) => {
                    outcome.problem = Some(match reason {
                        Reason::Stale => {
                            "The dataset changed after the preview. Nothing ran. Review it again."
                        }
                        Reason::CommandFailed => {
                            "zfs reported a failure. Check the state read afterwards."
                        }
                        other => refusal(other),
                    }
                    .into());
                    if reason == Reason::CommandFailed {
                        StatusCode::BAD_GATEWAY
                    } else {
                        StatusCode::CONFLICT
                    }
                }
            }
        }
        Err(Unreachable::NotRunning) => {
            outcome.problem = Some("No helper is running for your account. Nothing ran.".into());
            StatusCode::SERVICE_UNAVAILABLE
        }
        Err(Unreachable::NoAnswer) => {
            // The command may have run; never claim either way.
            outcome.problem = Some(
                "The helper did not answer in time. Check the dataset before trying again.".into(),
            );
            StatusCode::GATEWAY_TIMEOUT
        }
    };
    app.outcome(status, outcome).await
}

/// One line per planned snapshot, in plan order, with its native creation time.
fn created_lines(names: &[String], created: &BTreeMap<String, u64>) -> Vec<String> {
    names
        .iter()
        .map(|name| match created.get(name) {
            Some(secs) => {
                let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(*secs);
                format!("{name}, created {}", rfc3339(at))
            }
            None => format!("{name}, not found"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_spaces_are_quoted_for_display() {
        let args = vec!["snapshot".into(), "--".into(), "tank/my data@daily".into()];
        assert_eq!(
            shell(&args),
            "/usr/sbin/zfs snapshot -- 'tank/my data@daily'"
        );
    }
}
