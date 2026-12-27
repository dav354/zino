//! Render the available actions and turn submitted forms into preview requests.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use super::review::{prepare, present, review, review_granted};
use super::sharing;
use crate::messages::{Kind, problem};
use crate::preview::create::{PRESETS, Preset, create};
use crate::preview::{self, Action, Refusal, Refused, Work};
use crate::view::create::Input;
use crate::view::dataset::Changes;
use crate::view::field::Problem as FormProblem;
use crate::view::property::{Commands, INHERIT, Input as PropertyInput};
use crate::view::share_forms::Sharing;
use crate::view::{self, Edit, Frame, Outcome};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier, checkbox};
use crate::workflow::{Problem, datasets as flow};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use zino_core::change::{
    Create, FileAction, PropertyChange, SETTINGS, Setting, Target, Volume, mountpoint_args,
};
use zino_core::dataset::{self, DatasetKind};
use zino_core::discovery::Discovery;
use zino_core::format::{rfc3339, size_bytes};
use zino_core::query::{Query, Runner};
use zino_helper::Grant;

/// What the dataset page may offer. `access` is the helper's grant or why there is none.
pub(in crate::web) fn changes(
    found: &Discovery,
    name: &str,
    dependencies: Option<&dataset::Dependencies>,
    access: Result<Grant, String>,
) -> Changes {
    let dataset = found.datasets.as_ref().ok().and_then(|d| d.get(name));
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
        allow_live_removal,
        rewrite: zino_core::change::can_rewrite(&found.versions),
        allow_compare: dataset
            .is_some_and(|d| matches!(d.kind, DatasetKind::Filesystem { mounted: true, .. })),
    }
}

/// The creation form as submitted, or its address with the values to start from.
///
/// A missing value means "propose the preset's"; an empty one means "inherit".
#[derive(Deserialize)]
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
    sync: Option<String>,
    quota: Option<String>,
    reservation: Option<String>,
    #[serde(default, deserialize_with = "checkbox")]
    encrypted: bool,
    #[serde(default)]
    mountpoint: String,
    /// It refuses every field that nobody knows.
    #[serde(flatten)]
    sharing: sharing::Submitted,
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
            Setting::Sync => &self.sync,
            Setting::Quota => &self.quota,
            Setting::Reservation => &self.reservation,
            // Set on an existing filesystem.
            Setting::DefaultUserQuota | Setting::DefaultGroupQuota => &None,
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
            mountpoint: self.mountpoint.clone(),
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
        let draft = Create {
            parent: Target {
                name: self.dataset.clone(),
                guid: String::new(),
            },
            name: format!("{}/{}", self.dataset, self.name),
            volume,
            encrypted: self.encrypted,
            mountpoint: path(&self.mountpoint).map(str::to_owned),
            properties,
            inherited: Vec::new(),
        };
        create(runner, draft, preset).await
    }
}

/// A path of its own; an empty field inherits.
fn path(entered: &str) -> Option<&str> {
    (!entered.is_empty()).then_some(entered)
}

/// The values of a planned change, to return from its review to the form.
pub(super) fn edit(work: &Work) -> Option<Edit> {
    let (action, fields) = match work {
        Work::Create { plan, preset } => ("/changes/create", creation_fields(plan, preset)),
        Work::Snapshot(plan) => {
            let mut fields = vec![
                ("dataset", plan.dataset.clone()),
                ("name", plan.name.clone()),
            ];
            fields.extend(plan.recursive.then(|| ("recursive", "on".into())));
            ("/changes/snapshot", fields)
        }
        Work::Mountpoint(plan) => {
            let path = plan.path.clone().unwrap_or_default();
            let fields = vec![("dataset", plan.dataset().into()), ("mountpoint", path)];
            ("/changes/mountpoint", fields)
        }
        Work::Property(plans, rewrite) => {
            let mut fields = property_fields(plans);
            fields.extend(rewrite.iter().map(|_| ("existing", "on".into())));
            ("/changes/property", fields)
        }
        Work::Files(review) => match &review.work.action {
            FileAction::Rewrite | FileAction::Permissions(_) => return None,
            FileAction::Recordsize(size) => {
                let fields = vec![
                    ("dataset", review.work.dataset.name.clone()),
                    ("property", Setting::Recordsize.name().into()),
                    ("action", "set".into()),
                    ("value", size.clone()),
                    ("existing", "on".into()),
                ];
                ("/changes/property", fields)
            }
        },
        _ => return None,
    };
    Some(Edit {
        action,
        fields,
        further: Vec::new(),
    })
}

/// The first change is the one the form is about; only it can be a reset.
fn property_fields(plans: &[PropertyChange]) -> Vec<(&'static str, String)> {
    let Some((first, others)) = plans.split_first() else {
        return Vec::new();
    };
    let (action, value) = match &first.action {
        Action::Set(value) => ("set", value.clone()),
        Action::Inherit => ("inherit", String::new()),
        Action::Reset => ("reset", String::new()),
    };
    let mut fields = vec![
        ("dataset", first.dataset.clone()),
        ("property", first.setting.name().into()),
        ("action", action.into()),
        ("value", value),
    ];
    fields.extend(others.iter().map(|plan| {
        let value = plan.action.value().unwrap_or(INHERIT);
        (plan.setting.name(), value.to_owned())
    }));
    fields
}

fn creation_fields(plan: &Create, preset: &Preset) -> Vec<(&'static str, String)> {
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
    fields.extend(plan.mountpoint.iter().map(|p| ("mountpoint", p.clone())));
    fields.extend(plan.encrypted.then(|| ("encrypted", "on".into())));
    fields.extend(SETTINGS.into_iter().map(|setting| {
        let mut chosen = plan.properties.iter();
        let value = chosen.find(|(s, _)| *s == setting);
        (
            setting.name(),
            value.map_or(String::new(), |(_, v)| v.clone()),
        )
    }));
    fields
}

fn form_problem(refusal: Refusal, kind: Kind, dataset: &str) -> FormProblem {
    let problem = Problem::Planning(refusal);
    FormProblem {
        text: problem::text(&problem, kind, dataset),
        code: problem::code(&problem),
    }
}

/// Show the creation form with `refusal` as its problem, if given.
pub(in crate::web) async fn show_create(
    runner: &impl Runner,
    found: &Discovery,
    frame: Frame<'_>,
    input: &CreateInput,
    sharing: Option<Sharing>,
    refusal: Option<Refusal>,
) -> Response {
    let shown = match input.shown() {
        Ok(shown) => shown,
        Err(invalid) => return invalid,
    };
    let parent = match found
        .datasets
        .as_ref()
        .ok()
        .and_then(|d| d.get_key_value(&input.dataset))
    {
        Some((name, dataset)) if dataset::valid_name(name) => {
            let reading = runner.run(Query::SettableOf(name.clone())).await;
            dataset::settable(reading.capture())
                .ok()
                .and_then(|mut values| values.remove(name))
                .filter(|p| p.guid == dataset.guid)
        }
        _ => None,
    };
    let status = refusal
        .as_ref()
        .map_or(StatusCode::OK, |r| super::status(r.kind));
    let problem = refusal.map(|refusal| form_problem(refusal, Kind::Create, &input.dataset));
    let parent = parent.as_ref();
    view::create::create(found, frame, status, &shown, parent, sharing, problem)
}

/// The creation form, as a page or in the dialog. It needs the same access as the change.
pub(in crate::web) async fn create_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<CreateInput>,
) -> Response {
    let access = app.granted(&session.visit, &form.dataset, "Create dataset");
    if let Err(page) = access.await {
        return page;
    }
    creation(&app, &session, &form, None).await
}

async fn creation<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    form: &CreateInput,
    refusal: Option<Refusal>,
) -> Response {
    let found = app.read().await;
    let panel = app.panel(&session.visit).await;
    let site = app.site(&session.visit);
    let frame = Frame::new(&found, site, String::new(), "Create dataset".into(), panel);
    let sharing = sharing::offered(app, &found, &form.dataset, &form.sharing).await;
    show_create(&app.runner, &found, frame, form, sharing, refusal).await
}

pub(in crate::web) async fn preview_create<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<CreateInput>,
) -> Response {
    let planned = async {
        let planned = prepare(&app.runner, form.plan(&app.runner).await).await?;
        let further = sharing::plan(&app, &session, &planned.0, &form.sharing).await?;
        Ok((planned, further))
    };
    match planned.await {
        Ok((planned, further)) => {
            present(&app, &session, &form.dataset, planned, None, None, further).await
        }
        // Entered values stay in the form next to the reason.
        Err(refusal) => creation(&app, &session, &form, Some(refusal)).await,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct SnapshotForm {
    dataset: String,
    #[serde(default)]
    name: String,
    #[serde(default, deserialize_with = "checkbox")]
    recursive: bool,
}

pub(in crate::web) async fn snapshot_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<SnapshotForm>,
) -> Response {
    let access = app.granted(&session.visit, &form.dataset, "Take snapshot");
    if let Err(page) = access.await {
        return page;
    }
    take(&app, &session, &form, None).await
}

async fn take<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    form: &SnapshotForm,
    refusal: Option<Refusal>,
) -> Response {
    let found = app.read().await;
    let panel = app.panel(&session.visit).await;
    let site = app.site(&session.visit);
    let frame = Frame::new(&found, site, String::new(), "Take snapshot".into(), panel);
    let status = refusal
        .as_ref()
        .map_or(StatusCode::OK, |r| super::status(r.kind));
    let problem = refusal.map(|r| form_problem(r, Kind::Snapshot, &form.dataset));
    let values = (form.dataset.as_str(), form.name.as_str(), form.recursive);
    view::snapshot::take(&found, frame, status, values, problem)
}

pub(in crate::web) async fn preview_snapshot<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<SnapshotForm>,
) -> Response {
    let planned = preview::snapshot(&app.runner, &form.dataset, form.recursive, &form.name).await;
    match prepare(&app.runner, planned.map(Work::Snapshot)).await {
        Ok(planned) => present(&app, &session, &form.dataset, planned, None, None, None).await,
        Err(refusal) => take(&app, &session, &form, Some(refusal)).await,
    }
}

/// The mountpoint form as submitted, or its address. Empty means "inherit".
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct MountpointForm {
    dataset: String,
    mountpoint: Option<String>,
}

impl MountpointForm {
    fn path(&self) -> Option<&str> {
        self.mountpoint.as_deref().and_then(path)
    }
}

pub(in crate::web) async fn mountpoint_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<MountpointForm>,
) -> Response {
    let access = app.granted(&session.visit, &form.dataset, "Change mountpoint");
    if let Err(page) = access.await {
        return page;
    }
    relocate(&app, &session, &form, None).await
}

async fn relocate<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    form: &MountpointForm,
    refusal: Option<Refusal>,
) -> Response {
    let found = app.read().await;
    let panel = app.panel(&session.visit).await;
    let site = app.site(&session.visit);
    let title = "Change mountpoint".into();
    let frame = Frame::new(&found, site, String::new(), title, panel);
    let status = refusal
        .as_ref()
        .map_or(StatusCode::OK, |r| super::status(r.kind));
    let problem = refusal.map(|r| form_problem(r, Kind::Mountpoint, &form.dataset));
    let values = (form.dataset.as_str(), form.mountpoint.as_deref());
    view::mountpoint::mountpoint(&found, frame, status, values, problem)
}

/// The command of the form as it stands, before its review checks it.
pub(in crate::web) async fn mountpoint_commands(
    _: WriteSession,
    ValidForm(form): ValidForm<MountpointForm>,
) -> Response {
    let commands = preview::shell(&mountpoint_args(&form.dataset, form.path()));
    view::page(StatusCode::OK, &Commands { commands })
}

pub(in crate::web) async fn preview_mountpoint<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<MountpointForm>,
) -> Response {
    let planned = preview::mountpoint::preview(&app.runner, &form.dataset, form.path()).await;
    match prepare(&app.runner, planned).await {
        Ok(planned) => present(&app, &session, &form.dataset, planned, None, None, None).await,
        Err(refusal) => relocate(&app, &session, &form, Some(refusal)).await,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct CloneForm {
    pub(in crate::web) snapshot: String,
    pub(in crate::web) target: String,
}

pub(in crate::web) async fn preview_clone<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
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

/// The property form as submitted, or its address with the values to start from.
///
/// `property`, `action` and `value` describe the property the form is about. The other
/// fields carry further properties: empty for no change, `inherit` or a value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct PropertyForm {
    dataset: String,
    property: Option<String>,
    action: Option<String>,
    #[serde(default)]
    value: String,
    compression: Option<String>,
    atime: Option<String>,
    recordsize: Option<String>,
    sync: Option<String>,
    quota: Option<String>,
    reservation: Option<String>,
    defaultuserquota: Option<String>,
    defaultgroupquota: Option<String>,
    /// Also change the files that exist.
    #[serde(default, deserialize_with = "checkbox")]
    existing: bool,
}

impl PropertyForm {
    /// The chosen values, or the answer to a form that contradicts itself.
    fn input(&self) -> Result<PropertyInput, Response> {
        let invalid = |text: &'static str| (StatusCode::BAD_REQUEST, text).into_response();
        let focused = match self.property.as_deref().map(Setting::parse) {
            Some(None) => return Err(invalid("Unknown property.\n")),
            chosen => chosen.flatten(),
        };
        let action = match self.action.as_deref() {
            None => None,
            Some("set") => Some(Action::Set(self.value.clone())),
            Some("inherit") => Some(Action::Inherit),
            Some("reset") => Some(Action::Reset),
            Some(_) => return Err(invalid("Invalid form.\n")),
        };
        let others: BTreeMap<_, _> = [
            (Setting::Compression, &self.compression),
            (Setting::Atime, &self.atime),
            (Setting::Recordsize, &self.recordsize),
            (Setting::Sync, &self.sync),
            (Setting::Quota, &self.quota),
            (Setting::Reservation, &self.reservation),
            (Setting::DefaultUserQuota, &self.defaultuserquota),
            (Setting::DefaultGroupQuota, &self.defaultgroupquota),
        ]
        .into_iter()
        .filter_map(|(setting, value)| Some((setting, value.clone()?)))
        .filter(|(_, value)| !value.is_empty())
        .collect();
        let repeated = focused.is_some_and(|setting| others.contains_key(&setting));
        if repeated || (focused.is_none() && action.is_some()) {
            return Err(invalid("Invalid form.\n"));
        }
        Ok(PropertyInput {
            dataset: self.dataset.clone(),
            focused,
            unused: match action {
                Some(Action::Set(_)) | None => None,
                Some(_) => Some(self.value.clone()).filter(|value| !value.is_empty()),
            },
            action,
            others,
            existing: self.existing,
        })
    }
}

/// Without scripts nothing selects Set when the operator picks a value. Ask instead of
/// dropping the value; the scripts send none beside another choice.
async fn contradiction(runner: &impl Runner, input: &PropertyInput) -> Option<Refusal> {
    let (setting, value) = (input.focused?, input.unused.as_deref()?);
    let settable = preview::settable(runner, &input.dataset).await.ok()?;
    let now = settable.get(&input.dataset)?.values.get(&setting)?;
    let same = value == now.value || setting.canonical(value).as_deref() == Some(&now.value);
    (!same).then(|| {
        let problem = "You picked a value but did not select Set. Select Set to use the value, or pick the current one again. Nothing was planned.";
        preview::refuse(preview::Refused::Invalid, problem.into())
    })
}

/// Every chosen change, the property of the form first.
fn wanted(input: &PropertyInput) -> Vec<(Setting, Action)> {
    let first = input.focused.zip(input.action.clone());
    let others = input.others.iter().map(|(setting, value)| {
        let action = match value.as_str() {
            INHERIT => Action::Inherit,
            value => Action::Set(value.to_owned()),
        };
        (*setting, action)
    });
    first.into_iter().chain(others).collect()
}

async fn plan(runner: &impl Runner, input: &PropertyInput, grant: &Grant) -> Result<Work, Refusal> {
    let (dataset, grant) = (input.dataset.as_str(), grant.name.as_str());
    let conflict = |text: &str| preview::refuse(Refused::Invalid, text.into());
    match (input.existing, input.focused) {
        (true, Some(Setting::Recordsize)) => {
            // OpenZFS cannot change it in place, so this is no property change.
            let Some(Action::Set(size)) = input.action.as_ref().filter(|_| input.others.is_empty())
            else {
                return Err(conflict(
                    "To change existing files, select Set with a record size and leave the other properties as they are. Nothing was planned.",
                ));
            };
            let size = Setting::Recordsize
                .canonical(size)
                .ok_or_else(|| conflict(&preview::unsupported(Setting::Recordsize, size)))?;
            let action = FileAction::Recordsize(size);
            let review = preview::files::preview(runner, dataset, &action, grant).await?;
            Ok(Work::Files(review))
        }
        (existing, Some(Setting::Compression)) => {
            flow::property(runner, dataset, wanted(input), existing, grant).await
        }
        (true, _) => Err(conflict(
            "Only compression and record size can be applied to existing files. Nothing was planned.",
        )),
        (false, _) => flow::property(runner, dataset, wanted(input), false, grant).await,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct RewriteForm {
    dataset: String,
}

pub(in crate::web) async fn preview_rewrite<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<RewriteForm>,
) -> Response {
    let access = app.granted(&session.visit, &form.dataset, "Rewrite files");
    let grant = match access.await {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let action = FileAction::Rewrite;
    let planned = preview::files::preview(&app.runner, &form.dataset, &action, &grant.name).await;
    let planned = planned.map(Work::Files);
    review_granted(&app, &session, &form.dataset, planned, None, Some(grant)).await
}

pub(in crate::web) async fn permissions_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<RewriteForm>,
) -> Response {
    let access = app.granted(&session.visit, &form.dataset, "Apply permissions");
    if let Err(page) = access.await {
        return page;
    }
    let found = app.read().await;
    let panel = app.panel(&session.visit).await;
    let site = app.site(&session.visit);
    let heading = "Apply permissions".into();
    let frame = Frame::new(&found, site, String::new(), heading, panel);
    view::share_forms::existing(&found, frame, &form.dataset)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct PermissionsForm {
    dataset: String,
    #[serde(default, deserialize_with = "checkbox")]
    snapshot: bool,
}

pub(in crate::web) async fn preview_permissions<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<PermissionsForm>,
) -> Response {
    let access = app.granted(&session.visit, &form.dataset, "Apply permissions");
    let grant = match access.await {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let name = form
        .snapshot
        .then(|| format!("before-permissions-{}", rfc3339(SystemTime::now())));
    let planned = flow::permissions(&app.runner, &form.dataset, name.as_deref(), &grant.name).await;
    review_granted(&app, &session, &form.dataset, planned, None, Some(grant)).await
}

pub(in crate::web) async fn property_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<PropertyForm>,
) -> Response {
    let input = match form.input() {
        Ok(input) => input,
        Err(invalid) => return invalid,
    };
    let access = app.granted(&session.visit, &input.dataset, "Change properties");
    if let Err(page) = access.await {
        return page;
    }
    change(&app, &session, &input, None).await
}

/// Show the property form with `refusal` as its problem, if given.
async fn change<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    input: &PropertyInput,
    refusal: Option<Refusal>,
) -> Response {
    let dataset = input.dataset.as_str();
    let settable = match preview::settable(&app.runner, dataset).await {
        Ok(settable) => settable,
        // Without current values there is no form to show.
        Err(unreadable) => {
            let problem = Problem::Planning(refusal.unwrap_or(unreadable));
            let outcome = Outcome::dataset(dataset, "Change properties");
            return app
                .refuse(&session.visit, outcome, &problem, Kind::Property, dataset)
                .await;
        }
    };
    let found = app.read().await;
    let panel = app.panel(&session.visit).await;
    let site = app.site(&session.visit);
    let title = "Change properties".into();
    let frame = Frame::new(&found, site, String::new(), title, panel);
    let status = refusal
        .as_ref()
        .map_or(StatusCode::OK, |r| super::status(r.kind));
    let problem = refusal.map(|r| form_problem(r, Kind::Property, dataset));
    let Some(values) = settable.get(dataset) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    view::property::property(&found, frame, status, input, &settable, values, problem)
}

/// The commands of the form as it stands, before its review checks them.
pub(in crate::web) async fn property_commands<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _: WriteSession,
    ValidForm(form): ValidForm<PropertyForm>,
) -> Response {
    let input = match form.input() {
        Ok(input) => input,
        Err(invalid) => return invalid,
    };
    let found = match input.existing {
        true => Some(app.read().await),
        false => None,
    };
    view::property::commands(&input, wanted(&input), found.as_deref())
}

pub(in crate::web) async fn preview_property<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<PropertyForm>,
) -> Response {
    let input = match form.input() {
        Ok(input) => input,
        Err(invalid) => return invalid,
    };
    if let Some(refusal) = contradiction(&app.runner, &input).await {
        return change(&app, &session, &input, Some(refusal)).await;
    }
    let access = app.granted(&session.visit, &input.dataset, "Change properties");
    let grant = match access.await {
        Ok(grant) => grant,
        Err(page) => return page,
    };
    let planned = plan(&app.runner, &input, &grant).await;
    match prepare(&app.runner, planned).await {
        Ok(planned) => {
            present(
                &app,
                &session,
                &input.dataset,
                planned,
                None,
                Some(grant),
                None,
            )
            .await
        }
        // Entered values stay in the form next to the reason.
        Err(refusal) => change(&app, &session, &input, Some(refusal)).await,
    }
}
