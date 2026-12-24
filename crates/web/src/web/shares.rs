//! Forms, review and Apply for shares. The draft is one per host, like the files it changes.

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
use crate::view::share_forms::{self, DirectoryForm, ExportForm};
use crate::view::{Frame, Outcome, Shape, Step, page};
use crate::workflow::plans::Taken;
use crate::workflow::shares::{self as flow, Accounts, Host, Pending};
use crate::workflow::{self, Problem};
use zino_core::change::Owner;
use zino_core::discovery::Discovery;
use zino_core::query::{EXPORTFS, Runner};
use zino_core::share::{Access, Export, ExportPlan, OWN_EXPORTS};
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
    app: &'a App<R, V>,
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
    let wanted = app.draft.wanted(&path);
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
    app: &'a App<R, V>,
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

async fn saved<R: Runner, V: Verifier>(app: &App<R, V>, shape: Shape) -> Response {
    let mut outcome = Outcome::shares("Saved in the draft");
    outcome.message = Some(match app.draft.len() {
        0 => "The exports are already like this, so the draft is empty.".into(),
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
    app: &App<R, V>,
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
    let draft = app.draft.changes();
    let planned = flow::exports(&app.runner, &draft).await;
    let (plan, host) = ask.planned(planned).await?;
    let mut outcome = Outcome::shares(ask.heading);
    outcome.step = Some(Step::Review);
    outcome.difference = Some((OWN_EXPORTS, plan.difference().join("\n")));
    outcome.command = Some(format!("{EXPORTFS} -ra"));
    outcome.state = effects(&plan, &host);
    outcome.warning = warning(&plan);
    outcome.message = Some("The helper writes the file, loads it and compares the result with what the server offers. If they differ, it restores the former file.".into());
    Ok(present(app, session, outcome, Pending::Exports(plan, draft), notice).await)
}

async fn present<R: Runner, V: Verifier>(
    app: &App<R, V>,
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
    app: &'a App<R, V>,
    session: &'a WriteSession,
    dataset: &'a str,
) -> Ask<'a, R, V> {
    Ask {
        app,
        session,
        heading: format!("Owner of {dataset}"),
        dataset,
    }
}

async fn show_directory<R: Runner, V: Verifier>(
    ask: &Ask<'_, R, V>,
    wanted: Option<Owner>,
    problem: Option<(StatusCode, FormProblem)>,
) -> Result<Response, Response> {
    let runner = &ask.app.runner;
    let top = flow::top(runner, ask.dataset).await;
    let (_, path, now) = ask.planned(top).await?;
    let accounts = Accounts::read(runner).await;
    let show = |found: &Discovery, frame: Frame<'_>, status, problem| {
        let wanted = wanted.unwrap_or(now);
        let form = DirectoryForm::new(ask.dataset, path, now, wanted, &accounts, problem);
        share_forms::directory(found, frame, status, form)
    };
    Ok(ask.form(problem, show).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Right {
    Write,
    Read,
    None,
}

impl Right {
    /// A directory needs the search bit to be read.
    fn bits(&self) -> u32 {
        match self {
            Self::Write => 7,
            Self::Read => 5,
            Self::None => 0,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SubmittedOwner {
    dataset: String,
    owner: u32,
    group: u32,
    group_right: Right,
    others_right: Right,
    #[serde(default, deserialize_with = "checkbox")]
    keep_group: bool,
}

pub(super) async fn preview_directory<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<SubmittedOwner>,
) -> Result<Response, Response> {
    let ask = ask_owner(&app, &session, &form.dataset);
    ask.access().await?;
    let wanted = Owner {
        uid: form.owner,
        gid: form.group,
        mode: 0o700
            | form.group_right.bits() << 3
            | form.others_right.bits()
            | if form.keep_group { 0o2000 } else { 0 },
    };
    let plan = match flow::directory(&app.runner, &form.dataset, wanted).await {
        Ok(plan) => plan,
        Err(why) => {
            let problem = Some(form_problem(why));
            return show_directory(&ask, Some(wanted), problem).await;
        }
    };
    let accounts = Accounts::read(&app.runner).await;
    let mut outcome = Outcome::shares(format!("Review the owner of {}", form.dataset));
    outcome.step = Some(Step::Review);
    outcome.state_title = "Top directory";
    outcome.state = vec![
        format!("Now: {}", accounts.describe(plan.before)),
        format!("Then: {}", accounts.describe(plan.after)),
    ];
    let at = zino_core::format::quote(&plan.mountpoint);
    outcome.command = Some(format!(
        "chown {}:{} {at}\nchmod {:04o} {at}",
        plan.after.uid, plan.after.gid, plan.after.mode
    ));
    outcome.message =
        Some("Only the top directory changes. The files and directories in it keep theirs.".into());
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
pub(super) struct ApplyForm {
    plan: String,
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
        Taken::Expired(Pending::Exports(..)) => {
            return review_draft(&app, &session, Some(Problem::Expired)).await;
        }
        Taken::Expired(_) => return Err(ask.refuse(Problem::Expired).await),
        Taken::Missing | Taken::Unconfirmed(_) => {
            return Err(ask.refuse(Problem::Missing).await);
        }
    };
    if let Pending::Exports(_, reviewed) = &pending {
        let draft = app.draft.changes();
        if draft.is_empty() {
            return Err(ask.refuse(Problem::Missing).await);
        }
        if draft != *reviewed {
            return review_draft(&app, &session, Some(Problem::Changed(None))).await;
        }
    }
    let (label, target) = match &pending {
        Pending::Exports(..) => ("change NFS exports", OWN_EXPORTS),
        Pending::Directory(plan, _) => ("change owner", plan.dataset.name.as_str()),
    };
    let operation = app.hub.begin(label, target, &app.account.name);
    let applied = workflow::apply(&pending, &app.runner, &session.socket, None).await;
    let (state, note) = problem::outcome(applied.result.as_ref(), Kind::Shares, target);
    operation.finish(state, note);
    if let (Err(Problem::Changed(None)), Pending::Exports(..)) = (&applied.result, &pending) {
        // The new difference belongs to the same draft.
        return review_draft(&app, &session, Some(Problem::Changed(None))).await;
    }
    let mut outcome = Outcome::shares(format!("Done: {label}"));
    outcome.step = Some(Step::Result);
    if let Err(problem) = applied.result {
        outcome.heading = format!("Not done: {label}");
        if let Some(Payload::Refused(refused)) = applied.evidence.into_iter().next() {
            outcome.state_title = "Not accepted";
            outcome.state = refused;
        }
        return Err(app.refuse(shape, outcome, &problem, Kind::Shares, "").await);
    }
    outcome.message = Some(match &pending {
        Pending::Exports(_, draft) => {
            app.draft.applied(draft);
            "The NFS server offers exactly the reviewed exports.".into()
        }
        Pending::Directory(plan, accounts) => {
            format!(
                "{} now has {}.",
                plan.mountpoint,
                accounts.describe(plan.after)
            )
        }
    });
    Ok(app.outcome(shape, StatusCode::OK, outcome).await)
}
