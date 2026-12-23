//! Render the available actions and turn submitted forms into preview requests.

use super::review::{prepare, present, review};
use crate::change::{SETTINGS, Setting, Volume};
use crate::dataset::{self, DatasetKind};
use crate::discovery::Discovery;
use crate::format::size_bytes;
use crate::helper::Grant;
use crate::host::{Query, Runner};
use crate::messages::{self, Kind};
use crate::preview::create::{PRESETS, Preset, create};
use crate::preview::{self, Refusal, Refused, Work};
use crate::view::create::{Input, Problem as FormProblem};
use crate::view::dataset::Changes;
use crate::view::{self, Edit, Frame};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier, checkbox};
use crate::workflow::Problem;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

/// What the dataset page may offer. `access` is the helper's grant or why there is none.
pub(in crate::web) fn changes(
    found: &Discovery,
    name: &str,
    dependencies: Option<&dataset::Dependencies>,
    access: Result<Grant, String>,
) -> Changes {
    let dataset = found.datasets.as_ref().ok().and_then(|d| d.get(name));
    let volume = dataset.is_some_and(|d| matches!(d.kind, DatasetKind::Volume { .. }));
    let (allowed, allow_live_removal, note) = match access {
        Ok(grant) => (
            true,
            grant.name != name,
            format!(
                "The helper allows changes in {} and its descendants.",
                grant.name
            ),
        ),
        Err(note) => (false, false, note),
    };
    let key_status = dependencies
        .filter(|deps| deps.encryption_root.as_deref() == Some(name))
        .and_then(|_| found.properties.as_ref().ok()?.get(name))
        .filter(|properties| dataset.is_some_and(|d| d.guid == properties.guid))
        .and_then(|properties| properties.key_status.as_ref())
        .map(|status| status.value.as_str());
    Changes {
        note,
        key_loaded: key_status == Some("available"),
        key_locked: key_status == Some("unavailable"),
        allowed,
        dataset: name.into(),
        settings: SETTINGS
            .into_iter()
            .filter(|s| s.applies(volume))
            .map(Setting::name)
            .collect(),
        allow_live_removal,
        allow_compare: dataset
            .is_some_and(|d| matches!(d.kind, DatasetKind::Filesystem { mounted: true, .. })),
    }
}

/// The creation form as submitted, or its address with the values to start from.
///
/// A missing value means "propose the preset's"; an empty one means "inherit".
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct CreateInput {
    pub(in crate::web) dataset: String,
    #[serde(default)]
    name: String,
    preset: Option<String>,
    /// Another preset to switch to; only the form's own address accepts it.
    choose: Option<String>,
    size: Option<String>,
    volblocksize: Option<String>,
    compression: Option<String>,
    atime: Option<String>,
    recordsize: Option<String>,
    quota: Option<String>,
    reservation: Option<String>,
    #[serde(default, deserialize_with = "checkbox")]
    encrypted: bool,
}

fn find(preset: &str) -> Result<Preset, Response> {
    PRESETS
        .into_iter()
        .find(|p| p.id == preset)
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "Unknown preset.\n").into_response())
}

fn proposed(preset: &Preset, setting: Setting) -> &'static str {
    let mut values = preset.values.iter();
    values
        .find(|(s, _)| *s == setting)
        .map_or("", |(_, value)| *value)
}

impl CreateInput {
    fn value(&self, setting: Setting) -> Option<&str> {
        match setting {
            Setting::Compression => &self.compression,
            Setting::Atime => &self.atime,
            Setting::Recordsize => &self.recordsize,
            Setting::Quota => &self.quota,
            Setting::Reservation => &self.reservation,
        }
        .as_deref()
    }

    /// The form to show. Switching the preset replaces only values the operator left as proposed.
    pub(in crate::web) fn shown(&self) -> Result<Input, Response> {
        let from = find(self.preset.as_deref().unwrap_or("general"))?;
        let to = self.choose.as_deref().map_or(Ok(from), find)?;
        let keep = |value: Option<&str>, before: &str, after: &str| match value {
            Some(value) if value != before || from == to => value.to_owned(),
            _ => after.to_owned(),
        };
        let block = |preset: &Preset| preset.block_size.map_or(String::new(), |b| b.to_string());
        Ok(Input {
            dataset: self.dataset.clone(),
            name: self.name.clone(),
            preset: to,
            size: self.size.clone().unwrap_or_default(),
            block_size: keep(self.volblocksize.as_deref(), &block(&from), &block(&to)),
            encrypted: self.encrypted,
            values: SETTINGS
                .into_iter()
                .map(|s| (s, keep(self.value(s), proposed(&from, s), proposed(&to, s))))
                .collect(),
        })
    }

    fn volume(&self, preset: &Preset) -> Option<Option<Volume>> {
        if preset.block_size.is_none() {
            return (self.size.is_none() && self.volblocksize.is_none()).then_some(None);
        }
        let block_size = match self.volblocksize.as_deref() {
            None | Some("") => None,
            Some(value) => Some(size_bytes(value)?),
        };
        let size = size_bytes(self.size.as_deref()?)?;
        Some(Some(Volume { size, block_size }))
    }

    /// Plan the submitted creation.
    pub(in crate::web) async fn plan(&self, runner: &impl Runner) -> Result<Work, Refusal> {
        let preset = PRESETS
            .into_iter()
            .find(|p| self.choose.is_none() && Some(p.id) == self.preset.as_deref());
        let Some((preset, volume)) = preset.and_then(|p| Some((p, self.volume(&p)?))) else {
            return Err(preview::refuse(
                Refused::Invalid,
                "Invalid preset or volume size. Use whole bytes or a size such as 40G. Nothing was planned.".into(),
            ));
        };
        let properties = SETTINGS
            .into_iter()
            .filter_map(|s| Some((s, self.value(s).filter(|v| !v.is_empty())?.to_owned())))
            .collect();
        let name = format!("{}/{}", self.dataset, self.name);
        create(
            runner,
            &self.dataset,
            name,
            preset,
            volume,
            properties,
            self.encrypted,
        )
        .await
    }
}

/// The values of a planned creation, to return from its review to the form.
pub(super) fn edit(work: &Work) -> Option<Edit> {
    let Work::Create { plan, preset } = work else {
        return None;
    };
    let name = plan.name.rsplit('/').next().unwrap_or_default();
    let mut fields = vec![
        ("dataset", plan.parent.name.clone()),
        ("name", name.into()),
        ("preset", preset.id.into()),
    ];
    if let Some(volume) = plan.volume {
        fields.push(("size", volume.size.to_string()));
        let block = volume.block_size.map_or(String::new(), |b| b.to_string());
        fields.push(("volblocksize", block));
    }
    fields.extend(plan.encrypted.then(|| ("encrypted", "on".into())));
    fields.extend(SETTINGS.into_iter().map(|setting| {
        let mut chosen = plan.properties.iter();
        let value = chosen.find(|(s, _)| *s == setting);
        (
            setting.name(),
            value.map_or(String::new(), |(_, v)| v.clone()),
        )
    }));
    Some(Edit {
        action: "/changes/create",
        fields,
    })
}

/// Show the creation form with `refusal` as its problem, if given.
pub(in crate::web) async fn show_create(
    runner: &impl Runner,
    found: &Discovery,
    frame: Frame<'_>,
    input: &CreateInput,
    refusal: Option<Refusal>,
) -> Response {
    let shown = match input.shown() {
        Ok(shown) => shown,
        Err(invalid) => return invalid,
    };
    let parent = found
        .datasets
        .as_ref()
        .ok()
        .and_then(|d| d.get(&input.dataset));
    let settable = dataset::settable(runner.run(Query::Settable).await.capture()).ok();
    let parent = settable
        .as_ref()
        .and_then(|all| all.get(&input.dataset))
        .filter(|values| parent.is_some_and(|p| p.guid == values.guid));
    let status = refusal
        .as_ref()
        .map_or(StatusCode::OK, |r| super::status(r.kind));
    let problem = refusal.map(|refusal| {
        let problem = Problem::Planning(refusal);
        FormProblem {
            text: messages::problem(&problem, Kind::Create, &input.dataset),
            code: messages::problem_code(&problem),
        }
    });
    view::create::create(found, frame, status, &shown, parent, problem)
}

/// The creation form, as a page or in the dialog. It needs the same access as the change.
pub(in crate::web) async fn create_form<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<CreateInput>,
) -> Response {
    let access = app.granted(session.shape, &form.dataset, "Create dataset");
    if let Err(page) = access.await {
        return page;
    }
    creation(&app, &session, &form, None).await
}

async fn creation<R: Runner, V: Verifier>(
    app: &App<R, V>,
    session: &WriteSession,
    form: &CreateInput,
    refusal: Option<Refusal>,
) -> Response {
    let found = app.read().await;
    let panel = app.panel().await;
    let site = app.site(session.shape);
    let frame = Frame::new(&found, site, String::new(), "Create dataset".into(), panel);
    show_create(&app.runner, &found, frame, form, refusal).await
}

pub(in crate::web) async fn preview_create<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<CreateInput>,
) -> Response {
    let planned = prepare(&app.runner, form.plan(&app.runner).await).await;
    match planned {
        Ok(planned) => present(&app, &session, &form.dataset, planned, None, None).await,
        // Entered values stay in the form next to the reason.
        Err(refusal) => creation(&app, &session, &form, Some(refusal)).await,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct SnapshotForm {
    pub(in crate::web) dataset: String,
    name: String,
    #[serde(default, deserialize_with = "checkbox")]
    recursive: bool,
}

impl SnapshotForm {
    pub(in crate::web) async fn plan(&self, runner: &impl Runner) -> Result<Work, Refusal> {
        preview::snapshot(runner, &self.dataset, self.recursive, &self.name)
            .await
            .map(Work::Snapshot)
    }
}

pub(in crate::web) async fn preview_snapshot<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<SnapshotForm>,
) -> Response {
    let planned = form.plan(&app.runner).await;
    review(&app, &session, &form.dataset, planned, None).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct CloneForm {
    pub(in crate::web) snapshot: String,
    pub(in crate::web) target: String,
}

pub(in crate::web) async fn preview_clone<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<CloneForm>,
) -> Response {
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
#[serde(deny_unknown_fields)]
pub(in crate::web) struct PropertyForm {
    pub(in crate::web) dataset: String,
    property: String,
    action: String,
    #[serde(default)]
    value: String,
}

impl PropertyForm {
    /// The property and what to do with it, or the answer to an unknown choice.
    pub(in crate::web) fn action(&self) -> Result<(Setting, preview::Action), Response> {
        let invalid = |text: &'static str| (StatusCode::BAD_REQUEST, text).into_response();
        let setting =
            Setting::parse(&self.property).ok_or_else(|| invalid("Unknown property.\n"))?;
        let action = match self.action.as_str() {
            "set" => preview::Action::Set(self.value.clone()),
            "inherit" => preview::Action::Inherit,
            "reset" => preview::Action::Reset,
            _ => return Err(invalid("Invalid form.\n")),
        };
        Ok((setting, action))
    }
}

pub(in crate::web) async fn preview_property<R: Runner, V: Verifier>(
    State(app): State<std::sync::Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<PropertyForm>,
) -> Response {
    let (setting, action) = match form.action() {
        Ok(action) => action,
        Err(invalid) => return invalid,
    };
    let planned = preview::property(&app.runner, &form.dataset, setting, action)
        .await
        .map(Work::Property);
    review(&app, &session, &form.dataset, planned, None).await
}
