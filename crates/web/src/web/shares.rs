//! Forms, review and Apply for shares. The draft is one per host, like the files it changes.

pub(super) mod exports;
pub(super) mod nfsd;
pub(super) mod permissions;
pub(super) mod samba;

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use super::auth::WriteSession;
use super::{App, ValidForm, Verifier, Visit};
use crate::messages::{Kind, problem};
use crate::preview::{self, Refusal};
use crate::view::field::Problem as FormProblem;
use crate::view::{self, Frame, Outcome, Shape, Step, href};
use crate::workflow::accounts::{self as people, Accounts};
use crate::workflow::plans::Taken;
use crate::workflow::shares::{self as flow, Host, Pending, Reviewed};
use crate::workflow::{self, Problem};
use zino_core::accounts::PeopleAction;
use zino_core::acl::Permissions;
use zino_core::change::Passphrase;
use zino_core::discovery::Discovery;
use zino_core::query::{EXPORTFS, Runner};
use zino_core::share::{AccountAction, OWN_EXPORTS, OWN_NFS_CONF, OWN_SHARES, Protocol, SmbShare};
use zino_helper::Payload;

impl<R: Runner, V: Verifier> App<R, V> {
    /// Why shares cannot change, of `dataset` or at all.
    pub(super) async fn share_access(&self, dataset: Option<&str>) -> Result<(), workflow::Access> {
        let scope = flow::access(self.socket()).await?;
        match dataset {
            Some(name) => workflow::covering(&scope, name).map(drop),
            None => Ok(()),
        }
    }

    /// Which datasets the helper may share, as a question.
    pub(super) async fn shareable(&self) -> impl Fn(&str) -> bool + use<R, V> {
        let scope = flow::access(self.socket()).await.ok();
        move |name| {
            let scope = scope.as_ref();
            scope.is_some_and(|scope| workflow::covering(scope, name).is_ok())
        }
    }

    /// The same as text for a page.
    pub(super) async fn share_note(
        &self,
        visit: &Visit,
        dataset: Option<&str>,
    ) -> Result<(), String> {
        visit.may_change()?;
        let access = self.share_access(dataset).await;
        access.map_err(|denied| {
            problem::access(
                &denied,
                Kind::Shares,
                dataset.unwrap_or_default(),
                self.start(),
            )
        })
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
        let visit = &self.session.visit;
        self.app
            .refuse(visit, outcome, &problem, Kind::Shares, self.dataset)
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

    async fn form(
        &self,
        refusal: Option<Refusal>,
        show: impl FnOnce(&Discovery, Frame<'_>, StatusCode, Option<FormProblem>) -> Response,
    ) -> Response {
        let place = ("/shares", self.heading.as_str());
        let visit = &self.session.visit;
        self.app.form(visit, place, refusal, show).await
    }
}

/// Take the fields that begin with `kind` out of a form, without that beginning.
fn named(fields: &mut BTreeMap<String, String>, kind: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    fields.retain(|field, value| {
        let name = field.strip_prefix(kind);
        found.extend(name.map(|name| (name.to_owned(), std::mem::take(value))));
        name.is_none()
    });
    found
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DatasetQuery {
    dataset: String,
}

/// Ask for the dataset first; its share has a form of its own.
pub(super) async fn add<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
) -> Result<Response, Response> {
    let ask = Ask {
        app: &app,
        session: &session,
        heading: "Add share".into(),
        dataset: "",
    };
    ask.access().await?;
    let covers = app.shareable().await;
    let show = |found: &Discovery, frame: Frame<'_>, status, _| {
        view::shares::add(found, frame, status, &covers)
    };
    Ok(ask.form(None, show).await)
}

async fn saved<R: Runner, V: Verifier>(app: &Arc<App<R, V>>, visit: &Visit) -> Response {
    app.draft.touched(visit.name());
    let mut outcome = Outcome::shares("Saved in the draft");
    outcome.message = Some(match app.draft.len() {
        0 => "The shares are already like this, so the draft is empty.".into(),
        1 => "One change waits for its review. The host is unchanged.".into(),
        count => format!("{count} changes wait for their review. The host is unchanged."),
    });
    outcome.draft = app.draft.len() > 0;
    app.outcome(visit, StatusCode::OK, outcome).await
}

/// Ask before the draft is lost, because others may have worked on it.
pub(super) async fn ask_discard<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
) -> Response {
    let draft = app.draft.wanted();
    let mut outcome = Outcome::shares("Discard the draft of the shares");
    if draft.len() == 0 {
        outcome.message = Some("The draft is empty.".into());
        return app.outcome(&session.visit, StatusCode::OK, outcome).await;
    }
    let host = Host::read(&app.runner).await.ok();
    outcome.message = Some(format!(
        "The draft belongs to everyone who may change this host. So far {} worked on it. The host stays as it is.",
        app.draft.people().join(", ")
    ));
    outcome.state_title = "These changes are lost";
    let entries = draft.entries(host.as_ref());
    let lines = entries.iter().map(|e| format!("{} {}", e.what, e.title));
    outcome.state = lines.collect();
    outcome.discard = true;
    app.outcome(&session.visit, StatusCode::OK, outcome).await
}

pub(super) async fn discard<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
) -> Response {
    app.draft.clear();
    if session.visit.shape != Shape::Dialog {
        return Redirect::to("/shares").into_response();
    }
    let mut outcome = Outcome::shares("Draft discarded");
    outcome.message = Some("The host is unchanged.".into());
    app.outcome(&session.visit, StatusCode::OK, outcome).await
}

/// One change of the draft, as its review names it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EntryForm {
    kind: flow::EntryKind,
    name: String,
}

/// Take one change out of the draft and review the rest.
pub(super) async fn forget<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<EntryForm>,
) -> Result<Response, Response> {
    app.draft.forget(form.kind, &form.name);
    app.draft.touched(session.visit.name());
    if app.draft.len() == 0 {
        return Ok(saved(&app, &session.visit).await);
    }
    review_draft(&app, &session, None).await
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
    let host = ask.planned(Host::read(&app.runner).await).await?;
    let gone = app.draft.without_gone(&host);
    let gone = (!gone.is_empty()).then(|| {
        let names = gone.join(", ");
        format!("The dataset of {names} is gone, so the draft no longer has it.")
    });
    let draft = app.draft.wanted();
    let mut outcome = Outcome::shares(ask.heading);
    if let (0, Some(gone)) = (draft.len(), &gone) {
        outcome.message = Some(gone.clone());
        return Ok(app.outcome(&session.visit, StatusCode::OK, outcome).await);
    }
    outcome.entries = draft.entries(Some(&host));
    let plan = match host.plan(&app.runner, draft).await {
        Ok(plan) => plan,
        Err(why) => {
            // One of the changes can be the reason; without it the others can go on.
            let problem = Problem::Planning(why);
            return Err(app
                .refuse(&session.visit, outcome, &problem, Kind::Shares, "")
                .await);
        }
    };
    outcome.step = Some(Step::Review);
    describe(app, session, &mut outcome, &plan, &host, BTreeMap::new()).await;
    outcome.state.splice(0..0, gone);
    outcome.message = Some("The helper writes each file, loads it and compares the result with what the server offers. If they differ, it restores the former file.".into());
    Ok(present(app, session, outcome, Pending::Shares(plan), notice).await)
}

/// Add what `plan` does to a review. `tops` are the permissions that shared directories will
/// have by then, if they are not those of now.
pub(super) async fn describe<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    outcome: &mut Outcome,
    plan: &Reviewed,
    host: &Host,
    mut tops: BTreeMap<String, Permissions>,
) {
    let mut commands: Vec<_> = outcome.command.take().into_iter().collect();
    let mut warnings: Vec<_> = outcome.warning.take().into_iter().collect();
    if let Some(plan) = &plan.samba {
        let difference = plan.difference().join("\n");
        outcome.differences.push((OWN_SHARES.into(), difference));
        commands.extend(plan.commands());
        let effects = samba::effects(session, plan, host).await;
        outcome.state.extend(effects);
        warnings.extend(samba::warning(plan).map(str::to_owned));
    }
    if let Some(plan) = &plan.exports {
        let difference = plan.difference().join("\n");
        if !difference.is_empty() {
            outcome.differences.push((OWN_EXPORTS.into(), difference));
        }
        commands.extend(exports::commands(plan));
        commands.push(format!("{EXPORTFS} -ra"));
        outcome.state.extend(exports::effects(plan, host));
        warnings.extend(exports::warning(plan));
    }
    if !plan.directories.is_empty() {
        let accounts = Accounts::read(&app.runner).await;
        for change in &plan.directories {
            let (path, name) = (&change.mountpoint, &change.dataset.name);
            outcome.state.extend([
                format!("Permissions of {path} now: {}.", accounts.describe(&change.before)),
                format!("Permissions of {path} then: {}.", accounts.describe(&change.after)),
                format!("New files in {path} get the same access. Files that are there keep their permissions."),
            ]);
            if !change.enable.is_empty() {
                let line = format!("ACLs begin to count in {}.", change.enable.join(", "));
                outcome.state.push(line);
            }
            warnings.extend(preview::running_system(&app.runner, name));
            commands.push(change.commands());
            outcome.links.push((
                format!("Edit the permissions of {name}"),
                href("/shares/directory?proposed=on&dataset=", name),
            ));
            tops.insert(path.clone(), change.after.clone());
        }
    }
    let shares = plan.offered();
    warnings.extend(warn(app, outcome, &shares, &tops).await);
    outcome.warning = (!warnings.is_empty()).then(|| warnings.join(" "));
    outcome.command = Some(commands.join("\n"));
}

/// Name whom the permissions keep out of `shares`, and link the form that changes them.
async fn warn<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    outcome: &mut Outcome,
    shares: &[SmbShare],
    tops: &BTreeMap<String, Permissions>,
) -> Vec<String> {
    let lacking = samba::lacking_in(app, shares, tops).await;
    let found = app.known().await;
    let mut paths: Vec<_> = lacking.iter().map(|(_, path)| path).collect();
    paths.dedup();
    for path in paths {
        let datasets = found.datasets.iter().flatten();
        let mut holder = datasets.filter(|(_, dataset)| dataset.mounted_at() == Some(path));
        if let Some((name, _)) = holder.next() {
            outcome.links.push((
                format!("Owner and permissions of {name}"),
                href("/shares/directory?dataset=", name),
            ));
        }
    }
    lacking.into_iter().map(|(line, _)| line).collect()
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
                .refuse(&session.visit, outcome, &Problem::NoPlan, Kind::Shares, "")
                .await;
        }
    }
    if let Some(notice) = notice {
        outcome.notice(&notice, Kind::Shares, "", app.start());
    }
    app.outcome(&session.visit, StatusCode::OK, outcome).await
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
    let visit = &session.visit;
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
        Taken::Expired(Pending::NfsSettings(..)) => {
            return nfsd::review_draft(&app, &session, Some(Problem::Expired)).await;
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
    if let Pending::NfsSettings(_, reviewed) = &pending {
        let draft = app.nfsd.wanted();
        if draft.is_empty() {
            return Err(ask.refuse(Problem::Missing).await);
        }
        if draft != *reviewed {
            return nfsd::review_draft(&app, &session, Some(Problem::Changed(None))).await;
        }
    }
    let kind = match &pending {
        Pending::Account(..) => Kind::Accounts,
        Pending::People(_) => Kind::People,
        Pending::RestartNfs(_) | Pending::NfsSettings(..) => Kind::Nfs,
        _ => Kind::Shares,
    };
    let result = |heading: String| match kind {
        Kind::Shares | Kind::Nfs => Outcome::shares(heading),
        _ => Outcome::accounts(heading),
    };
    let password = match people::password(&pending, form.passphrase, form.repeat_passphrase) {
        Ok(password) => password,
        Err(wrong) => {
            let outcome = result("Not done".into());
            let problem = Problem::Passphrase(wrong);
            return Err(app.refuse(visit, outcome, &problem, kind, "").await);
        }
    };
    let names = match &pending {
        Pending::Shares(plan) => plan.names(),
        _ => String::new(),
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
            (Some(_), None) => ("change SMB shares", names.as_str()),
            (None, Some(_)) => ("change NFS exports", names.as_str()),
            (Some(_), Some(_)) => ("change shares", names.as_str()),
            (None, None) => ("change permissions", names.as_str()),
        },
        Pending::RestartNfs(_) => ("restart NFS server", "nfs-server"),
        Pending::NfsSettings(..) => ("change NFS server", OWN_NFS_CONF),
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
    let operation = app.hub.begin(label, target, visit.name(), None);
    let mut applied = workflow::apply(
        &pending,
        &app.runner,
        &session.socket,
        visit.name(),
        password,
    )
    .await;
    let mut done = Vec::new();
    if let Pending::Shares(plan) = &pending {
        done = plan.lines();
        plan.applied(&app.draft, applied.completed);
        applied.result = applied
            .result
            .map_err(|cause| match (applied.sent, plan.parts()) {
                (true, parts) if parts.len() > 1 => cause.after(&parts, applied.completed),
                _ => cause,
            });
    }
    let (state, note, native) =
        problem::outcome(applied.result.as_ref(), kind, target, app.start());
    operation.finish(state, note, native);
    if let Err(Problem::Changed(None)) = &applied.result {
        // The new difference belongs to the same draft.
        let notice = Some(Problem::Changed(None));
        match &pending {
            Pending::Shares(_) => return review_draft(&app, &session, notice).await,
            Pending::NfsSettings(..) => {
                return nfsd::review_draft(&app, &session, notice).await;
            }
            _ => {}
        }
    }
    let mut outcome = result(format!("Done: {label}"));
    outcome.step = Some(Step::Result);
    if let Pending::Shares(plan) = &pending {
        // Whoever still cannot use a share must not learn it from the client.
        let lacking = warn(&app, &mut outcome, &plan.offered(), &BTreeMap::new()).await;
        outcome.warning = (!lacking.is_empty()).then(|| lacking.join(" "));
    }
    if let (Ok(()), Pending::NfsSettings(_, done)) = (&applied.result, &pending) {
        app.nfsd.applied(done);
    }
    if let (Ok(()), Pending::Directory(plan, _)) = (&applied.result, &pending) {
        // What someone chose by hand takes the place of the proposal.
        app.draft.let_in(&plan.mountpoint, false);
    }
    if let Err(problem) = applied.result {
        outcome.heading = format!("Not done: {label}");
        if let Some(Payload::Refused(refused)) = applied.evidence.pop() {
            outcome.state_title = "Not accepted";
            outcome.state = refused;
        }
        return Err(app.refuse(visit, outcome, &problem, kind, "").await);
    }
    outcome.message = Some(match &pending {
        Pending::Shares(plan) => {
            outcome.state = done;
            if let Some(change) = plan.directories.first() {
                outcome.links.push((
                    "Apply the permissions to existing files too".into(),
                    href("/changes/permissions?dataset=", &change.dataset.name),
                ));
            }
            let shares = plan.offered();
            let open = shares.iter().map(|share| {
                let address = view::shares::addresses(Protocol::Smb, &app.host, &share.name);
                format!("Open {}: {}", share.name, address.join(" or "))
            });
            outcome.state.extend(open);
            "The host offers exactly the reviewed shares.".into()
        }
        Pending::NfsSettings(..) => "The NFS server runs with the new settings.".into(),
        Pending::RestartNfs(_) => "The NFS server is running again.".into(),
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
    Ok(app.outcome(visit, StatusCode::OK, outcome).await)
}
