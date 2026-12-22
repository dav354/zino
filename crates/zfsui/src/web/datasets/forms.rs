//! Render the available actions and turn submitted forms into preview requests.

use super::{access, review::review, session};
use crate::change::{SETTINGS, Setting, Volume};
use crate::dataset;
use crate::discovery::Discovery;
use crate::host::{Query, Runner};
use crate::preview::create::{PRESETS, Preset, create};
use crate::preview::{self, Work};
use crate::view::{Changes, CreateField, CreateForm};
use crate::web::{App, Verifier, unauthenticated};
use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

fn creation_form(preset: Preset, parent: Option<&dataset::Settable>) -> CreateForm {
    let fields = SETTINGS
        .into_iter()
        .filter(|s| s.applies(preset.block_size.is_some()))
        .map(|setting| {
            let fallback = if setting.inheritable() {
                parent
                    .and_then(|p| p.values.get(&setting))
                    .map_or_else(|| "unknown".to_owned(), |p| format!("inherit {}", p.value))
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
}

pub(in crate::web) async fn changes<R: Runner, V: Verifier>(
    app: &App<R, V>,
    found: &Discovery,
    name: &str,
    dependencies: Option<&dataset::Dependencies>,
) -> Option<Changes> {
    let dataset = found.datasets.as_ref().ok()?.get(name)?;
    let volume = matches!(dataset.kind, dataset::DatasetKind::Volume { .. });
    let (allowed, allow_live_removal, note) = match access(app, name).await {
        Ok(grant) => (
            true,
            grant.name != name,
            format!(
                "The helper allows dataset creation, snapshots, clones and property changes in {} and its descendants.",
                grant.name
            ),
        ),
        Err(note) => (false, false, note),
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
            .map(|preset| creation_form(preset, parent))
            .collect()
    } else {
        Vec::new()
    };
    let settings = SETTINGS
        .into_iter()
        .filter(|s| s.applies(volume))
        .map(Setting::name)
        .collect();
    let key_status = dependencies
        .filter(|deps| deps.encryption_root.as_deref() == Some(name))
        .and_then(|_| found.properties.as_ref().ok()?.get(name))
        .filter(|properties| properties.guid == dataset.guid)
        .and_then(|properties| properties.key_status.as_ref())
        .map(|status| status.value.as_str());
    Some(Changes {
        note,
        key_loaded: key_status == Some("available"),
        key_locked: key_status == Some("unavailable"),
        allowed,
        dataset: name.into(),
        settings,
        presets,
        allow_live_removal,
        allow_compare: matches!(
            dataset.kind,
            dataset::DatasetKind::Filesystem { mounted: true, .. }
        ),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct CreateInput {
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
    encrypted: Option<String>,
}

pub(in crate::web) async fn preview_create<R: Runner, V: Verifier>(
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
    let volume = if preset.block_size.is_some() {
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
    let encrypted = match form.encrypted.as_deref() {
        Some("on") => true,
        None => false,
        Some(_) => return (StatusCode::BAD_REQUEST, "Invalid form.\n").into_response(),
    };
    let planned = create(
        &app.runner,
        &form.dataset,
        name,
        preset,
        volume,
        properties,
        encrypted,
    )
    .await;
    review(&app, &session, &form.dataset, planned, None).await
}

#[derive(Deserialize)]
pub(in crate::web) struct SnapshotForm {
    dataset: String,
    name: String,
    recursive: Option<String>,
}

pub(in crate::web) async fn preview_snapshot<R: Runner, V: Verifier>(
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
#[serde(deny_unknown_fields)]
pub(in crate::web) struct CloneForm {
    snapshot: String,
    target: String,
}

pub(in crate::web) async fn preview_clone<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    headers: HeaderMap,
    Form(form): Form<CloneForm>,
) -> Response {
    let Some(session) = session(&app, &headers) else {
        return unauthenticated();
    };
    if app.writes.get().is_none() {
        return (StatusCode::FORBIDDEN, "serve runs with --read-only.\n").into_response();
    }
    let Some(snapshot) = dataset::SnapshotName::parse(&form.snapshot) else {
        return (
            StatusCode::BAD_REQUEST,
            "Use the full source snapshot name.\n",
        )
            .into_response();
    };
    let planned = preview::clone::clone_snapshot(&app.runner, &form.snapshot, &form.target).await;
    review(&app, &session, snapshot.dataset().as_str(), planned, None).await
}

#[derive(Deserialize)]
pub(in crate::web) struct PropertyForm {
    dataset: String,
    property: String,
    action: String,
    #[serde(default)]
    value: String,
}

pub(in crate::web) async fn preview_property<R: Runner, V: Verifier>(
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
        "set" => preview::Action::Set(form.value),
        "inherit" => preview::Action::Inherit,
        "reset" => preview::Action::Reset,
        _ => return (StatusCode::BAD_REQUEST, "Invalid form.\n").into_response(),
    };
    let planned = preview::property(&app.runner, &form.dataset, setting, action)
        .await
        .map(Work::Property);
    review(&app, &session, &form.dataset, planned, None).await
}
