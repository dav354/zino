//! Forms, review and Apply for shares. The draft is one per host, like the files it changes.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use super::auth::WriteSession;
use super::{App, ValidForm, Verifier, checkbox, problem_status};
use crate::messages::{Kind, problem};
use crate::preview::Refusal;
use crate::view::field::Problem as FormProblem;
use crate::view::share_forms::{self, DirectoryForm, ExportForm, SmbForm};
use crate::view::{Frame, Outcome, Shape, Step, page};
use crate::workflow::plans::Taken;
use crate::workflow::shares::{self as flow, Accounts, Host, Pending};
use crate::workflow::{self, Problem};
use zino_core::accounts::PeopleAction;
use zino_core::acl::Permissions;
use zino_core::change::{Owner, Passphrase};
use zino_core::discovery::Discovery;
use zino_core::query::{EXPORTFS, Runner};
use zino_core::share::{
    Access, AccountAction, Export, ExportPlan, OWN_EXPORTS, OWN_SHARES, SmbChanges, SmbPlan,
    SmbShare, key,
};
use zino_helper::{Payload, covering};

impl<R: Runner, V: Verifier> App<R, V> {
    /// Why shares cannot change, of `dataset` or at all.
    pub(super) async fn share_access(&self, dataset: Option<&str>) -> Result<(), workflow::Access> {
        let grants = flow::access(self.writes.get().map(|socket| socket.as_path())).await?;
        match dataset {
            Some(name) if covering(&grants, name).is_none() => Err(workflow::Access::Outside(
                grants.into_iter().map(|grant| grant.name).collect(),
            )),
            _ => Ok(()),
        }
    }

    /// The same as text for a page.
    pub(super) async fn share_note(&self, dataset: Option<&str>) -> Result<(), String> {
        let access = self.share_access(dataset).await;
        access.map_err(|denied| problem::access(&denied, Kind::Shares, dataset.unwrap_or_default()))
    }
}

/// One request about shares, whose refusals all look alike.
struct Ask<'a, R, V> {
    app: &'a Arc<App<R, V>>,
    session: &'a WriteSession,
    heading: String,
    /// Empty for the whole draft.
    dataset: &'a str,
}

impl<R: Runner, V: Verifier> Ask<'_, R, V> {
    async fn refuse(&self, problem: Problem) -> Response {
        let outcome = Outcome::shares(&self.heading);
        let shape = self.session.shape;
        self.app
            .refuse(shape, outcome, &problem, Kind::Shares, self.dataset)
            .await
    }

    async fn access(&self) -> Result<(), Response> {
        let dataset = Some(self.dataset).filter(|name| !name.is_empty());
        match self.app.share_access(dataset).await {
            Ok(()) => Ok(()),
            Err(denied) => Err(self.refuse(Problem::Access(denied)).await),
        }
    }

    async fn planned<T>(&self, planned: Result<T, Refusal>) -> Result<T, Response> {
        match planned {
            Ok(value) => Ok(value),
            Err(why) => Err(self.refuse(Problem::Planning(why)).await),
        }
    }

    /// The parts around a form, with the status for its problem.
    async fn form(
        &self,
        problem: Option<(StatusCode, FormProblem)>,
        show: impl FnOnce(&Discovery, Frame<'_>, StatusCode, Option<FormProblem>) -> Response,
    ) -> Response {
        let found = self.app.read().await;
        let panel = self.app.panel().await;
        let site = self.app.site(self.session.shape);
        let frame = Frame::new(&found, site, "/shares".into(), self.heading.clone(), panel);
        let (status, problem) = problem.unzip();
        show(&found, frame, status.unwrap_or(StatusCode::OK), problem)
    }
}

fn form_problem(refusal: Refusal) -> (StatusCode, FormProblem) {
    let problem = Problem::Planning(refusal);
    let text = problem::text(&problem, Kind::Shares, "");
    let form = FormProblem {
        // The form itself is the plan here.
        text: text.replace(" Nothing was planned.", ""),
        code: problem::code(&problem),
    };
    (problem_status(&problem), form)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DatasetQuery {
    dataset: String,
}

/// One host or network per line.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SubmittedExport {
    dataset: String,
    #[serde(default)]
    write: String,
    #[serde(default)]
    read: String,
    #[serde(default, deserialize_with = "checkbox")]
    descendants: bool,
    #[serde(default, deserialize_with = "checkbox")]
    trust_root: bool,
    #[serde(default, deserialize_with = "checkbox")]
    asynchronous: bool,
}

impl SubmittedExport {
    fn export(&self, path: &str) -> Export {
        let clients = |text: &str, write| {
            let names = text.split_whitespace().map(str::to_owned);
            names.map(|who| Access { who, write }).collect::<Vec<_>>()
        };
        let mut all = clients(&self.write, true);
        all.extend(clients(&self.read, false));
        Export {
            path: path.into(),
            clients: all,
            asynchronous: self.asynchronous,
            trust_root: self.trust_root,
            descendants: self.descendants,
        }
    }
}

pub(super) async fn export_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<DatasetQuery>,
) -> Result<Response, Response> {
    let ask = ask_export(&app, &session, &form.dataset);
    ask.access().await?;
    let host = ask.planned(Host::read(&app.runner).await).await?;
    let (path, _) = ask.planned(host.mounted(&form.dataset)).await?;
    let wanted = app.draft.wanted().exports.remove(&path);
    let export = wanted.unwrap_or_else(|| host.saved(&path));
    let export = export.unwrap_or(Export {
        path,
        clients: Vec::new(),
        asynchronous: false,
        trust_root: false,
        descendants: false,
    });
    Ok(show_export(&ask, &host, &export, None).await)
}

fn ask_export<'a, R, V>(
    app: &'a Arc<App<R, V>>,
    session: &'a WriteSession,
    dataset: &'a str,
) -> Ask<'a, R, V> {
    Ask {
        app,
        session,
        heading: format!("Export {dataset} over NFS"),
        dataset,
    }
}

async fn show_export<R: Runner, V: Verifier>(
    ask: &Ask<'_, R, V>,
    host: &Host,
    export: &Export,
    problem: Option<(StatusCode, FormProblem)>,
) -> Response {
    ask.form(problem, |found, frame, status, problem| {
        let below = host.below(&export.path);
        let form = ExportForm::new(ask.dataset, export, &below, problem);
        share_forms::export(found, frame, status, form)
    })
    .await
}

/// Check one export and put it into the draft.
pub(super) async fn save_export<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<SubmittedExport>,
) -> Result<Response, Response> {
    let ask = ask_export(&app, &session, &form.dataset);
    ask.access().await?;
    let host = ask.planned(Host::read(&app.runner).await).await?;
    let (path, _) = ask.planned(host.mounted(&form.dataset)).await?;
    let export = form.export(&path);
    match flow::save(&app.draft, &host, &path, Some(export.clone())) {
        Ok(()) => Ok(saved(&app, session.shape).await),
        Err(why) => Ok(show_export(&ask, &host, &export, Some(form_problem(why))).await),
    }
}

/// The line that the form would write, unchecked.
pub(super) async fn export_line<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _session: WriteSession,
    ValidForm(form): ValidForm<SubmittedExport>,
) -> Response {
    let host = Host::read(&app.runner).await;
    let path = host.and_then(|host| host.mounted(&form.dataset));
    let line = match path {
        Ok((path, _)) => Some(form.export(&path)).filter(|export| !export.clients.is_empty()),
        Err(_) => None,
    };
    let commands = line.map(|export| export.line()).unwrap_or_default();
    page(
        StatusCode::OK,
        &crate::view::property::Commands { commands },
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ShareQuery {
    dataset: String,
    /// Empty for a new share.
    #[serde(default)]
    share: String,
}

/// `share` is the name before the change. Each account has its own field.
#[derive(Deserialize)]
#[serde(try_from = "BTreeMap<String, String>")]
pub(super) struct SubmittedShare {
    dataset: String,
    share: String,
    name: String,
    accounts: Vec<Access>,
}

impl TryFrom<BTreeMap<String, String>> for SubmittedShare {
    type Error = &'static str;

    fn try_from(mut fields: BTreeMap<String, String>) -> Result<Self, Self::Error> {
        let mut take = |name| fields.remove(name).ok_or("a field is missing");
        let (dataset, share, name) = (take("dataset")?, take("share")?, take("name")?);
        let mut accounts = Vec::new();
        for (field, right) in fields {
            let who = field.strip_prefix("access:").ok_or("unknown field")?;
            let write = match right.as_str() {
                "none" => continue,
                "read" => false,
                "write" => true,
                _ => return Err("unknown right"),
            };
            accounts.push(Access {
                who: who.into(),
                write,
            });
        }
        Ok(Self {
            dataset,
            share,
            name: name.trim().into(),
            accounts,
        })
    }
}

impl SubmittedShare {
    fn share(&self, path: &str) -> SmbShare {
        SmbShare {
            name: self.name.clone(),
            path: path.into(),
            accounts: self.accounts.clone(),
        }
    }
}

fn ask_smb<'a, R, V>(
    app: &'a Arc<App<R, V>>,
    session: &'a WriteSession,
    dataset: &'a str,
) -> Ask<'a, R, V> {
    Ask {
        app,
        session,
        heading: format!("Share {dataset} over SMB"),
        dataset,
    }
}

pub(super) async fn smb_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<ShareQuery>,
) -> Result<Response, Response> {
    let ask = ask_smb(&app, &session, &form.dataset);
    ask.access().await?;
    let host = ask.planned(Host::read(&app.runner).await).await?;
    ask.planned(host.smb_ready()).await?;
    let (path, _) = ask.planned(host.mounted(&form.dataset)).await?;
    let mut draft = app.draft.wanted().samba;
    let share = if form.share.is_empty() {
        let mut waiting = draft.into_values().flatten();
        waiting.find(|share| share.path == path)
    } else {
        let at = key(&form.share);
        let saved = || host.saved_smb().into_iter().find(|s| key(&s.name) == at);
        draft.remove(&at).unwrap_or_else(saved)
    };
    let former = share.as_ref().map(|share| share.name.clone());
    let share = share.unwrap_or_else(|| SmbShare {
        name: form.dataset.rsplit('/').next().unwrap_or_default().into(),
        path,
        accounts: Vec::new(),
    });
    let former = former.unwrap_or(form.share);
    Ok(show_smb(&ask, &former, &share, None).await)
}

async fn show_smb<R: Runner, V: Verifier>(
    ask: &Ask<'_, R, V>,
    former: &str,
    share: &SmbShare,
    problem: Option<(StatusCode, FormProblem)>,
) -> Response {
    let accounts = Accounts::read(&ask.app.runner).await;
    ask.form(problem, |found, frame, status, problem| {
        let form = SmbForm::new(ask.dataset, former, share, &accounts, problem);
        share_forms::smb(found, frame, status, form)
    })
    .await
}

/// Check one Samba share and put it into the draft.
pub(super) async fn save_smb<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<SubmittedShare>,
) -> Result<Response, Response> {
    let ask = ask_smb(&app, &session, &form.dataset);
    ask.access().await?;
    let host = ask.planned(Host::read(&app.runner).await).await?;
    let (path, _) = ask.planned(host.mounted(&form.dataset)).await?;
    let share = form.share(&path);
    let mut changes = SmbChanges::new();
    if !form.share.is_empty() {
        changes.insert(key(&form.share), None);
    }
    changes.insert(key(&share.name), Some(share.clone()));
    let free = flow::free_name(&app.draft, &host, &form.share, &share.name);
    match free.and_then(|()| flow::save_smb(&app.draft, &host, changes)) {
        Ok(()) => Ok(saved(&app, session.shape).await),
        Err(why) => Ok(show_smb(&ask, &form.share, &share, Some(form_problem(why))).await),
    }
}

/// The section that the form would write, unchecked.
pub(super) async fn smb_text<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _session: WriteSession,
    ValidForm(form): ValidForm<SubmittedShare>,
) -> Response {
    let host = Host::read(&app.runner).await;
    let path = host.and_then(|host| host.mounted(&form.dataset));
    let commands = match path {
        Ok((path, _)) if !form.accounts.is_empty() => form.share(&path).text(),
        _ => String::new(),
    };
    page(
        StatusCode::OK,
        &crate::view::property::Commands { commands },
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NameForm {
    share: String,
}

pub(super) async fn remove_smb<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<NameForm>,
) -> Result<Response, Response> {
    let ask = Ask {
        app: &app,
        session: &session,
        heading: format!("Stop sharing {}", form.share),
        dataset: "",
    };
    ask.access().await?;
    let host = ask.planned(Host::read(&app.runner).await).await?;
    let end = SmbChanges::from([(key(&form.share), None)]);
    ask.planned(flow::save_smb(&app.draft, &host, end)).await?;
    Ok(saved(&app, session.shape).await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PathForm {
    path: String,
}

pub(super) async fn remove<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<PathForm>,
) -> Result<Response, Response> {
    let ask = Ask {
        app: &app,
        session: &session,
        heading: format!("Stop exporting {}", form.path),
        dataset: "",
    };
    ask.access().await?;
    let host = ask.planned(Host::read(&app.runner).await).await?;
    ask.planned(flow::save(&app.draft, &host, &form.path, None))
        .await?;
    Ok(saved(&app, session.shape).await)
}

async fn saved<R: Runner, V: Verifier>(app: &Arc<App<R, V>>, shape: Shape) -> Response {
    let mut outcome = Outcome::shares("Saved in the draft");
    outcome.message = Some(match app.draft.len() {
        0 => "The shares are already like this, so the draft is empty.".into(),
        1 => "One change waits for its review. The host is unchanged.".into(),
        count => format!("{count} changes wait for their review. The host is unchanged."),
    });
    outcome.draft = app.draft.len() > 0;
    app.outcome(shape, StatusCode::OK, outcome).await
}

pub(super) async fn discard<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _session: WriteSession,
) -> Response {
    app.draft.clear();
    Redirect::to("/shares").into_response()
}

/// Review the whole draft against the host as it is now.
pub(super) async fn review<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
) -> Result<Response, Response> {
    review_draft(&app, &session, None).await
}

async fn review_draft<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    notice: Option<Problem>,
) -> Result<Response, Response> {
    let ask = Ask {
        app,
        session,
        heading: "Review shares".into(),
        dataset: "",
    };
    ask.access().await?;
    let planned = flow::review(&app.runner, app.draft.wanted()).await;
    let (plan, host) = ask.planned(planned).await?;
    let mut outcome = Outcome::shares(ask.heading);
    outcome.step = Some(Step::Review);
    let mut commands = Vec::new();
    if let Some(samba) = &plan.samba {
        let difference = samba.difference().join("\n");
        outcome.differences.push((OWN_SHARES, difference));
        commands.extend(samba.commands());
        outcome.state = smb_effects(app, session, samba, &host).await;
    }
    if let Some(exports) = &plan.exports {
        let difference = exports.difference().join("\n");
        outcome.differences.push((OWN_EXPORTS, difference));
        commands.push(format!("{EXPORTFS} -ra"));
        outcome.state.extend(effects(exports, &host));
        outcome.warning = warning(exports);
    }
    outcome.command = Some(commands.join("\n"));
    outcome.message = Some("The helper writes each file, loads it and compares the result with what the server offers. If they differ, it restores the former file.".into());
    Ok(present(app, session, outcome, Pending::Shares(plan), notice).await)
}

pub(super) async fn present<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    mut outcome: Outcome,
    pending: Pending,
    notice: Option<Problem>,
) -> Response {
    match app.share_plans.insert(&session.token, pending, None) {
        Some(id) => outcome.plan = Some(id),
        None => {
            return app
                .refuse(session.shape, outcome, &Problem::NoPlan, Kind::Shares, "")
                .await;
        }
    }
    if let Some(notice) = notice {
        outcome.notice(&notice, Kind::Shares, "");
    }
    app.outcome(session.shape, StatusCode::OK, outcome).await
}

/// Who loses the connection, and who gets less than the share promises.
async fn smb_effects<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    plan: &SmbPlan,
    host: &Host,
) -> Vec<String> {
    let mut lines = Vec::new();
    let closing = plan.closing();
    if !host.files.smbd_runs {
        lines.push("Samba is not running. It offers the shares once it starts.".into());
    } else if !closing.is_empty() {
        match flow::connections(&session.socket).await {
            Some(used) => {
                let hit = used
                    .iter()
                    .filter(|used| closing.iter().any(|name| key(name) == key(&used.share)));
                lines.extend(
                    hit.map(|used| format!("Disconnects {} from {}.", used.machine, used.share)),
                );
            }
            None => lines.push(format!(
                "Disconnects every client of {}. Who that is could not be read.",
                closing.join(", ")
            )),
        }
    }
    let accounts = Accounts::read(&app.runner).await;
    let known = flow::accounts(Some(&session.socket)).await;
    for share in plan.changes().values().flatten() {
        if let Ok(known) = &known {
            let people = share.accounts.iter().filter(|a| !a.who.starts_with('@'));
            let without = people.filter(|a| known.entries.get(&a.who) != Some(&true));
            lines.extend(without.map(|access| {
                format!("{} cannot use {} yet: the account has no SMB password or is disabled. Change that under Accounts.", access.who, share.name)
            }));
        }
        let Ok(directory) = app.runner.permissions(share.path.clone()).await else {
            continue;
        };
        for access in accounts.hindered(share, &directory) {
            lines.push(format!(
                "{} may {} the share {}, but the permissions of {} do not allow it. Change them with Owner and permissions.",
                access.who,
                if access.write { "write to" } else { "read" },
                share.name,
                share.path
            ));
        }
    }
    lines
}

/// What the difference of the file does not show.
fn effects(plan: &ExportPlan, host: &Host) -> Vec<String> {
    let mut lines = Vec::new();
    if !host.files.nfsd_runs {
        lines.push("The NFS server is not running. It offers the exports once it starts.".into());
    }
    let changes = plan.changes();
    let wanted: Vec<_> = changes.values().flatten().collect();
    for export in wanted.iter().filter(|export| !export.descendants) {
        let below = host.below(&export.path);
        if !below.is_empty() {
            lines.push(format!(
                "Clients of {} see empty directories instead of {}.",
                export.path,
                below.join(", ")
            ));
        }
    }
    let others = plan.activated.iter();
    lines.extend(others.map(|export| format!("Also becomes active: {export}")));
    let ended = plan.ended.iter();
    lines.extend(ended.map(|export| format!("Ends, because no file defines it: {export}")));
    lines
}

fn warning(plan: &ExportPlan) -> Option<&'static str> {
    let changes = plan.changes();
    let any = |risk: fn(&Export) -> bool| changes.values().flatten().any(risk);
    match (any(|e| e.trust_root), any(|e| e.asynchronous)) {
        (true, true) => Some(
            "Root on a client can change every file, and a crash of this host can lose data that clients count as saved.",
        ),
        (true, false) => Some("Root on a client can read and change every file."),
        (false, true) => Some("A crash of this host can lose data that clients count as saved."),
        (false, false) => None,
    }
}

pub(super) async fn directory_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<DatasetQuery>,
) -> Result<Response, Response> {
    let ask = ask_owner(&app, &session, &form.dataset);
    ask.access().await?;
    show_directory(&ask, None, None).await
}

fn ask_owner<'a, R, V>(
    app: &'a Arc<App<R, V>>,
    session: &'a WriteSession,
    dataset: &'a str,
) -> Ask<'a, R, V> {
    Ask {
        app,
        session,
        heading: format!("Permissions of {dataset}"),
        dataset,
    }
}

async fn show_directory<R: Runner, V: Verifier>(
    ask: &Ask<'_, R, V>,
    wanted: Option<Permissions>,
    problem: Option<(StatusCode, FormProblem)>,
) -> Result<Response, Response> {
    let runner = &ask.app.runner;
    let top = flow::top(runner, ask.dataset).await;
    let (_, path, now) = ask.planned(top).await?;
    let accounts = Accounts::read(runner).await;
    let show = |found: &Discovery, frame: Frame<'_>, status, problem| {
        let wanted = wanted.as_ref().unwrap_or(&now);
        let form = DirectoryForm::new(ask.dataset, path, &now, wanted, &accounts, problem);
        share_forms::directory(found, frame, status, form)
    };
    Ok(ask.form(problem, show).await)
}

/// Accounts and groups with an entry of their own have a field each.
#[derive(Deserialize)]
#[serde(try_from = "BTreeMap<String, String>")]
pub(super) struct SubmittedPermissions {
    dataset: String,
    wanted: Permissions,
}

/// A directory needs the search bit to be read.
fn right(text: &str) -> Option<u8> {
    match text {
        "write" => Some(7),
        "read" => Some(5),
        "none" => Some(0),
        // The form offers an uncommon combination only if it is there already.
        other => other.parse().ok().filter(|bits| *bits <= 7),
    }
}

impl TryFrom<BTreeMap<String, String>> for SubmittedPermissions {
    type Error = &'static str;

    fn try_from(mut fields: BTreeMap<String, String>) -> Result<Self, Self::Error> {
        let keep_group = match fields.remove("keep_group").as_deref() {
            None => 0,
            Some("on") => 0o2000,
            Some(_) => return Err("not a checkbox"),
        };
        let mut take = |name| fields.remove(name).ok_or("a field is missing");
        let dataset = take("dataset")?;
        let number = |text: String| text.parse().map_err(|_| "not a number");
        let (uid, gid) = (number(take("owner")?)?, number(take("group")?)?);
        let bits = |text: &str| right(text).map(u32::from).ok_or("unknown right");
        let (group, others) = (bits(&take("group_right")?)?, bits(&take("others_right")?)?);
        let (mut users, mut groups) = (BTreeMap::new(), BTreeMap::new());
        for (field, value) in fields {
            let (kind, id) = field.split_once(':').ok_or("unknown field")?;
            let entries = match kind {
                "user" => &mut users,
                "group" => &mut groups,
                _ => return Err("unknown field"),
            };
            let id: u32 = number(id.into())?;
            if !value.is_empty() {
                entries.insert(id, right(&value).ok_or("unknown right")?);
            }
        }
        // It would never count.
        users.remove(&uid);
        let mode = keep_group | 0o700 | group << 3 | others;
        Ok(Self {
            dataset,
            wanted: Permissions::granting(Owner { uid, gid, mode }, users, groups),
        })
    }
}

pub(super) async fn preview_directory<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<SubmittedPermissions>,
) -> Result<Response, Response> {
    let ask = ask_owner(&app, &session, &form.dataset);
    ask.access().await?;
    let plan = match flow::directory(&app.runner, &form.dataset, form.wanted.clone()).await {
        Ok(plan) => plan,
        Err(why) => {
            let problem = Some(form_problem(why));
            return show_directory(&ask, Some(form.wanted), problem).await;
        }
    };
    let accounts = Accounts::read(&app.runner).await;
    let mut outcome = Outcome::shares(format!("Review the permissions of {}", form.dataset));
    outcome.step = Some(Step::Review);
    outcome.state_title = "Top directory";
    outcome.state = vec![
        format!("Now: {}", accounts.describe(&plan.before)),
        format!("Then: {}", accounts.describe(&plan.after)),
    ];
    if !plan.enable.is_empty() {
        let line = format!("ACLs begin to count in {}.", plan.enable.join(", "));
        outcome.state.push(line);
    }
    if plan.before.inherited.is_some() && plan.after.inherited.is_none() {
        outcome
            .state
            .push("New files no longer inherit an ACL.".into());
    }
    outcome.command = Some(plan.commands());
    outcome.message = Some(
        match plan.after.acl {
            Some(_) => "New files and directories get the same access. Existing ones keep theirs until you apply it to them.",
            None => "Only the top directory changes. The files and directories in it keep theirs until you apply it to them.",
        }
        .into(),
    );
    Ok(present(
        &app,
        &session,
        outcome,
        Pending::Directory(plan, accounts),
        None,
    )
    .await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AccountForm {
    name: String,
    action: AccountAction,
}

/// Review who can sign in over SMB; a password follows with Apply.
pub(super) async fn preview_account<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<AccountForm>,
) -> Response {
    let mut outcome = Outcome::accounts(format!("SMB account of {}", form.name));
    let socket = Some(session.socket.as_path());
    let planned = flow::account(&app.runner, socket, &form.name, form.action).await;
    let (plan, minimum) = match planned {
        Ok(planned) => planned,
        Err(problem) => {
            return app
                .refuse(session.shape, outcome, &problem, Kind::Accounts, "")
                .await;
        }
    };
    outcome.step = Some(Step::Review);
    let name = &plan.name;
    outcome.state = match (plan.action, plan.before) {
        (AccountAction::SetPassword, None) => {
            vec![format!("{name} can sign in to the shares that allow it.")]
        }
        (AccountAction::SetPassword, Some(false)) => {
            vec![format!("{name} can sign in again, with the new password.")]
        }
        (AccountAction::SetPassword, Some(true)) => {
            vec!["The new password replaces the present one.".into()]
        }
        (AccountAction::Enable, _) => {
            vec![format!("{name} can sign in again, with the same password.")]
        }
        (AccountAction::Disable, _) => vec![
            format!("{name} cannot sign in any more. Samba keeps the password."),
            "Open connections stay until they end.".into(),
        ],
        (AccountAction::Remove, _) => vec![
            format!("{name} cannot sign in any more. Samba forgets the password."),
            "Open connections stay until they end.".into(),
        ],
    };
    outcome.command = Some(plan.command());
    outcome.message = Some("The Linux account and its password stay as they are.".into());
    outcome.passphrase = plan.needs_password();
    outcome.repeat_passphrase = plan.needs_password();
    outcome.secret = ("password", minimum);
    present(
        &app,
        &session,
        outcome,
        Pending::Account(plan, minimum),
        None,
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ApplyForm {
    plan: String,
    /// Wiped when the form is dropped.
    #[serde(default)]
    passphrase: Option<Passphrase>,
    #[serde(default)]
    repeat_passphrase: Option<Passphrase>,
}

pub(super) async fn apply<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<ApplyForm>,
) -> Response {
    super::detached(async move { run(app, session, form).await.into_response() }).await
}

async fn run<R: Runner, V: Verifier>(
    app: Arc<App<R, V>>,
    session: WriteSession,
    form: ApplyForm,
) -> Result<Response, Response> {
    let shape = session.shape;
    let ask = Ask {
        app: &app,
        session: &session,
        heading: "Plan not available".into(),
        dataset: "",
    };
    let pending = match app.share_plans.take(&form.plan, &session.token, "") {
        Taken::Ready(pending) => pending,
        Taken::Expired(Pending::Shares(_)) => {
            return review_draft(&app, &session, Some(Problem::Expired)).await;
        }
        Taken::Expired(_) => return Err(ask.refuse(Problem::Expired).await),
        Taken::Missing | Taken::Unconfirmed(_) => {
            return Err(ask.refuse(Problem::Missing).await);
        }
    };
    if let Pending::Shares(reviewed) = &pending {
        let draft = app.draft.wanted();
        if draft.len() == 0 {
            return Err(ask.refuse(Problem::Missing).await);
        }
        if draft != reviewed.draft {
            return review_draft(&app, &session, Some(Problem::Changed(None))).await;
        }
    }
    let kind = match &pending {
        Pending::Account(..) => Kind::Accounts,
        Pending::People(_) => Kind::People,
        _ => Kind::Shares,
    };
    let result = |heading: String| match kind {
        Kind::Shares => Outcome::shares(heading),
        _ => Outcome::accounts(heading),
    };
    let password = match flow::password(&pending, form.passphrase, form.repeat_passphrase) {
        Ok(password) => password,
        Err(wrong) => {
            let outcome = result("Not done".into());
            let problem = Problem::Passphrase(wrong);
            return Err(app.refuse(shape, outcome, &problem, kind, "").await);
        }
    };
    let (label, target) = match &pending {
        Pending::Account(plan, _) => (
            match plan.action {
                AccountAction::SetPassword => "set SMB password",
                AccountAction::Disable => "disable SMB account",
                AccountAction::Enable => "enable SMB account",
                AccountAction::Remove => "remove SMB account",
            },
            plan.name.as_str(),
        ),
        Pending::Shares(plan) => match (&plan.samba, &plan.exports) {
            (Some(_), None) => ("change SMB shares", OWN_SHARES),
            (None, _) => ("change NFS exports", OWN_EXPORTS),
            (Some(_), Some(_)) => ("change shares", "SMB and NFS"),
        },
        Pending::Directory(plan, _) => ("change permissions", plan.dataset.name.as_str()),
        Pending::People(plan) => (
            match plan.action {
                PeopleAction::CreateAccount => "create account",
                PeopleAction::CreateGroup => "create group",
                PeopleAction::Join => "add group member",
                PeopleAction::Leave => "remove group member",
            },
            plan.name.as_str(),
        ),
    };
    let operation = app.hub.begin(label, target, &app.account.name);
    let mut applied = workflow::apply(&pending, &app.runner, &session.socket, password).await;
    if let Pending::Shares(plan) = &pending {
        plan.applied(&app.draft, applied.completed);
        applied.result = applied
            .result
            .map_err(|cause| match (applied.sent, &plan.parts()[..]) {
                (true, parts @ [_, _]) => Problem::Partial {
                    done: parts[..applied.completed].to_vec(),
                    failed: parts[applied.completed],
                    skipped: parts[applied.completed + 1..].to_vec(),
                    cause: Box::new(cause),
                },
                _ => cause,
            });
    }
    let (state, note) = problem::outcome(applied.result.as_ref(), kind, target);
    operation.finish(state, note);
    if let (Err(Problem::Changed(None)), Pending::Shares(_)) = (&applied.result, &pending) {
        // The new difference belongs to the same draft.
        return review_draft(&app, &session, Some(Problem::Changed(None))).await;
    }
    let mut outcome = result(format!("Done: {label}"));
    outcome.step = Some(Step::Result);
    if let Err(problem) = applied.result {
        outcome.heading = format!("Not done: {label}");
        if let Some(Payload::Refused(refused)) = applied.evidence.pop() {
            outcome.state_title = "Not accepted";
            outcome.state = refused;
        }
        return Err(app.refuse(shape, outcome, &problem, kind, "").await);
    }
    outcome.message = Some(match &pending {
        Pending::Shares(_) => "The host offers exactly the reviewed shares.".into(),
        Pending::Account(plan, _) => match plan.after() {
            Some(true) => format!("{} can sign in over SMB.", plan.name),
            _ => format!("{} cannot sign in over SMB.", plan.name),
        },
        Pending::People(plan) => match (plan.action, &plan.group) {
            (PeopleAction::Join, Some((group, _))) => format!("{} is in {group}.", plan.name),
            (PeopleAction::Leave, Some((group, _))) => {
                format!("{} is no longer in {group}.", plan.name)
            }
            _ => format!("{} exists.", plan.name),
        },
        Pending::Directory(plan, accounts) => {
            format!(
                "{} now has {}.",
                plan.mountpoint,
                accounts.describe(&plan.after)
            )
        }
    });
    Ok(app.outcome(shape, StatusCode::OK, outcome).await)
}
