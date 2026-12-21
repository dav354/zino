//! Dataset changes through reviewed plans (ADR 0023).
//!
//! `serve` builds each preview from a fresh unprivileged reading and binds it
//! to the helper's grant. Apply re-reads, then the helper checks everything
//! again as root. Forms work without JavaScript.

use std::collections::BTreeMap;

use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::plans::Taken;
use super::{App, Verifier, blank, refusal, rfc3339, token, unauthenticated};
use crate::change::{SETTINGS, Setting, Volume, in_subtree};
use crate::dataset;
use crate::discovery::Discovery;
use crate::helper::{self, DatasetRequest, Grant, Reason, Unreachable};
use crate::host::{Query, Runner};
use crate::preview::create::{PRESETS, create};
use crate::preview::{self, Refusal, Refused, Work};
use crate::view::{Changes, CreateField, CreateForm, Outcome};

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
    let dataset = found.datasets.as_ref().ok()?.get(name)?;
    let volume = matches!(dataset.kind, dataset::DatasetKind::Volume { .. });
    let (allowed, note) = match access(app, name).await {
        Ok(grant) => (
            true,
            format!(
                "The helper allows dataset creation, snapshots and property changes in {} and its descendants.",
                grant.name
            ),
        ),
        Err(note) => (false, note),
    };
    let presets = if allowed && !volume {
        let values = dataset::settable(app.runner.run(Query::Settable).await.capture());
        let parent = values
            .as_ref()
            .ok()
            .and_then(|v| v.get(name))
            .filter(|p| p.guid == dataset.guid);
        PRESETS
            .into_iter()
            .map(|preset| {
                let fields = SETTINGS
                    .into_iter()
                    .filter(|s| s.applies(preset.volume))
                    .map(|setting| {
                        let fallback = if setting.inheritable() {
                            parent.and_then(|p| p.values.get(&setting)).map_or_else(
                                || "unknown".to_owned(),
                                |p| format!("inherit {}", p.value),
                            )
                        } else {
                            "no local limit or reservation".into()
                        };
                        let value = preset
                            .values
                            .iter()
                            .find(|(s, _)| *s == setting)
                            .map_or("", |(_, v)| *v);
                        CreateField {
                            name: setting.name(),
                            value,
                            fallback,
                        }
                    })
                    .collect();
                CreateForm { preset, fields }
            })
            .collect()
    } else {
        Vec::new()
    };
    let settings = SETTINGS
        .into_iter()
        .filter(|s| s.applies(volume))
        .map(Setting::name)
        .collect();
    Some(Changes {
        note,
        allowed,
        dataset: name.into(),
        settings,
        presets,
    })
}

fn session<R: Runner, V: Verifier>(app: &App<R, V>, headers: &HeaderMap) -> Option<String> {
    token(headers)
        .filter(|_| app.signed_in(headers))
        .map(str::to_owned)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateInput {
    dataset: String,
    name: String,
    preset: String,
    size: Option<String>,
    volblocksize: Option<String>,
    compression: Option<String>,
    atime: Option<String>,
    recordsize: Option<String>,
    quota: Option<String>,
    reservation: Option<String>,
}

pub(super) async fn preview_create<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(form): Form<CreateInput>,
) -> Response {
    let Some(session) = session(&app, &headers) else {
        return unauthenticated();
    };
    if app.writes.get().is_none() {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    }
    let invalid = || {
        (
            StatusCode::BAD_REQUEST,
            "Invalid preset or volume size. Use decimal bytes.\n",
        )
            .into_response()
    };
    let Some(preset) = PRESETS.into_iter().find(|p| p.id == form.preset) else {
        return invalid();
    };
    let volume = if preset.volume {
        let Some(size) = form.size.and_then(|s| s.parse().ok()) else {
            return invalid();
        };
        let Ok(block_size) = form
            .volblocksize
            .filter(|s| !s.is_empty())
            .map(|s| s.parse())
            .transpose()
        else {
            return invalid();
        };
        Some(Volume { size, block_size })
    } else if form.size.is_some() || form.volblocksize.is_some() {
        return invalid();
    } else {
        None
    };
    let properties = [
        (Setting::Compression, form.compression),
        (Setting::Atime, form.atime),
        (Setting::Recordsize, form.recordsize),
        (Setting::Quota, form.quota),
        (Setting::Reservation, form.reservation),
    ]
    .into_iter()
    .filter_map(|(s, value)| Some((s, value.filter(|v| !v.is_empty())?)))
    .collect();
    let name = format!("{}/{}", form.dataset, form.name);
    let planned = create(&app.runner, &form.dataset, name, preset, volume, properties).await;
    review(&app, &session, &form.dataset, planned, None).await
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
    let planned = preview::snapshot(&app.runner, &form.dataset, recursive, &form.name)
        .await
        .map(Work::Snapshot);
    review(&app, &session, &form.dataset, planned, None).await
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
    let action = match form.action.as_str() {
        "set" => preview::Action::Set(&form.value),
        "inherit" => preview::Action::Inherit,
        "reset" => preview::Action::Reset,
        _ => return (StatusCode::BAD_REQUEST, "Invalid form.\n").into_response(),
    };
    let planned = preview::property(&app.runner, &form.dataset, setting, action)
        .await
        .map(Work::Property);
    review(&app, &session, &form.dataset, planned, None).await
}

/// The status for a refusal shared with the CLI.
pub(super) fn status(kind: Refused) -> StatusCode {
    match kind {
        Refused::ReadFailed => StatusCode::BAD_GATEWAY,
        Refused::NotFound => StatusCode::NOT_FOUND,
        Refused::Invalid => StatusCode::BAD_REQUEST,
        Refused::Conflict => StatusCode::CONFLICT,
    }
}

/// Plan the same operation again from fresh readings.
async fn replan<R: Runner, V: Verifier>(app: &App<R, V>, work: &Work) -> Result<Work, Refusal> {
    let dataset = work.dataset();
    match work {
        Work::Create { plan, preset } => {
            create(
                &app.runner,
                dataset,
                plan.name.clone(),
                *preset,
                plan.volume,
                plan.properties.clone(),
            )
            .await
        }
        Work::Snapshot(plan) => preview::snapshot(&app.runner, dataset, plan.recursive, &plan.name)
            .await
            .map(Work::Snapshot),
        Work::Property(plan) => preview::property(
            &app.runner,
            dataset,
            plan.setting,
            match plan.value.as_deref() {
                Some(value) => preview::Action::Set(value),
                None if plan.recursive => preview::Action::Reset,
                None => preview::Action::Inherit,
            },
        )
        .await
        .map(Work::Property),
    }
}

/// Check access and size, store the plan and show it, with `notice` as the problem if given.
async fn review<R: Runner, V: Verifier>(
    app: &App<R, V>,
    session: &str,
    dataset: &str,
    planned: Result<Work, Refusal>,
    notice: Option<&str>,
) -> Response {
    let previewed = match planned {
        Ok(work) => preview::change(&app.runner, &work)
            .await
            .map(|preview| (work, preview)),
        Err(refusal) => Err(refusal),
    };
    let (work, preview) = match previewed {
        Ok(previewed) => previewed,
        Err(refusal) => {
            let mut outcome = page(dataset, refusal.heading);
            outcome.problem = Some(refusal.problem);
            outcome.state = refusal.state;
            return app.outcome(status(refusal.kind), outcome).await;
        }
    };
    let mut outcome = page(dataset, preview.heading);
    let fail = |mut outcome: Outcome, status: StatusCode, problem: String| async move {
        outcome.problem = Some(problem);
        app.outcome(status, outcome).await
    };
    let grant = match access(app, dataset).await {
        Ok(grant) => grant,
        Err(note) => return fail(outcome, StatusCode::SERVICE_UNAVAILABLE, note).await,
    };
    if !helper::fits(&work.request(&grant)) {
        let problem = "The plan names too many datasets for one request. Choose a smaller subtree. Nothing was planned.";
        return fail(outcome, StatusCode::PAYLOAD_TOO_LARGE, problem.into()).await;
    }
    outcome.state_title = preview.state_title;
    outcome.state = preview.state;
    outcome.message = Some(preview.message);
    outcome.command = Some(preview.command);
    outcome.confirm = work.confirm();
    outcome.problem = notice.map(str::to_owned);
    let confirm = work.confirm();
    outcome.plan = app
        .changes
        .insert(session, Pending { grant, work }, confirm);
    if outcome.plan.is_none() {
        let problem = "Could not create a plan. Nothing was planned.";
        return fail(outcome, StatusCode::INTERNAL_SERVER_ERROR, problem.into()).await;
    }
    app.outcome(StatusCode::OK, outcome).await
}

#[derive(Deserialize)]
pub(super) struct ApplyForm {
    plan: String,
    /// The typed target name, only for irreversible plans.
    #[serde(default)]
    confirm: String,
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
    let pending = match app.changes.take(&form.plan, &session, &form.confirm) {
        Taken::Ready(pending) => pending,
        Taken::Expired(pending) => {
            let mut outcome = page(pending.work.dataset(), pending.work.label());
            outcome.problem = Some("The preview is older than two minutes. Nothing ran.".into());
            return app.outcome(StatusCode::CONFLICT, outcome).await;
        }
        // The typed text is not shown again; a fresh review asks for it anew.
        Taken::Unconfirmed(pending) => {
            let dataset = pending.work.dataset().to_owned();
            let planned = replan(&app, &pending.work).await;
            let notice = "The typed name did not match. Nothing ran. Review the plan and type the name again.";
            return review(&app, &session, &dataset, planned, Some(notice)).await;
        }
        Taken::Missing => {
            let mut outcome = blank("", "Plan not available");
            outcome.problem = Some(
                "This plan was already applied, belongs to another session or no longer exists. Nothing ran."
                    .into(),
            );
            return app.outcome(StatusCode::GONE, outcome).await;
        }
    };
    let work = &pending.work;
    let dataset = work.dataset().to_owned();
    let mut outcome = page(&dataset, work.label());
    // The same checks as the preview; any difference means a fresh review.
    let again = replan(&app, work).await;
    if again.as_ref().ok() != Some(work) {
        outcome.problem = Some(match again {
            Err(refusal) => refusal
                .problem
                .replace("Nothing was planned.", "Nothing ran."),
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
                    .map(|r| format!("{}: {}", r.name, preview::shown(plan.setting, r)))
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
                        Reason::CommandFailed if matches!(work, Work::Create { .. }) => {
                            "zfs reported a failure. Check whether the dataset exists before trying again."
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
