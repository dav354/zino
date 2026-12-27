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
use super::{App, ValidForm, Verifier, Visit, problem_status};
use crate::messages::{Kind, problem};
use crate::preview::Refusal;
use crate::view::field::Problem as FormProblem;
use crate::view::{Frame, Outcome, Step};
use crate::workflow::accounts::{self as people};
use crate::workflow::plans::Taken;
use crate::workflow::shares::{self as flow, Host, Pending, Reviewed};
use crate::workflow::{self, Problem};
use zino_core::accounts::PeopleAction;
use zino_core::acl::Permissions;
use zino_core::change::Passphrase;
use zino_core::discovery::Discovery;
use zino_core::query::{EXPORTFS, Runner};
use zino_core::share::{AccountAction, OWN_EXPORTS, OWN_NFS_CONF, OWN_SHARES};
use zino_helper::{Payload, covering};

impl<R: Runner, V: Verifier> App<R, V> {
    /// Why shares cannot change, of `dataset` or at all.
    pub(super) async fn share_access(&self, dataset: Option<&str>) -> Result<(), workflow::Access> {
        let grants = flow::access(self.socket()).await?;
        match dataset {
            Some(name) if covering(&grants, name).is_none() => Err(workflow::Access::Outside(
                grants.into_iter().map(|grant| grant.name).collect(),
            )),
            _ => Ok(()),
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

    /// The parts around a form, with the status for its problem.
    async fn form(
        &self,
        problem: Option<(StatusCode, FormProblem)>,
        show: impl FnOnce(&Discovery, Frame<'_>, StatusCode, Option<FormProblem>) -> Response,
    ) -> Response {
        let (found, panel) = self.app.around(&self.session.visit).await;
        let site = self.app.site(&self.session.visit);
        let frame = Frame::new(&found, site, "/shares".into(), self.heading.clone(), panel);
        let (status, problem) = problem.unzip();
        show(&found, frame, status.unwrap_or(StatusCode::OK), problem)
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

fn form_problem(refusal: Refusal) -> (StatusCode, FormProblem) {
    // The form itself is the plan here.
    let text = refusal.problem.replace(" Nothing was planned.", "");
    let problem = Problem::Planning(refusal);
    let form = FormProblem {
        text,
        code: problem::code(&problem),
    };
    (problem_status(&problem), form)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DatasetQuery {
    dataset: String,
}

async fn saved<R: Runner, V: Verifier>(app: &Arc<App<R, V>>, visit: &Visit) -> Response {
    let mut outcome = Outcome::shares("Saved in the draft");
    outcome.message = Some(match app.draft.len() {
        0 => "The shares are already like this, so the draft is empty.".into(),
        1 => "One change waits for its review. The host is unchanged.".into(),
        count => format!("{count} changes wait for their review. The host is unchanged."),
    });
    outcome.draft = app.draft.len() > 0;
    app.outcome(visit, StatusCode::OK, outcome).await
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
    describe(app, session, &mut outcome, &plan, &host, None).await;
    outcome.message = Some("The helper writes each file, loads it and compares the result with what the server offers. If they differ, it restores the former file.".into());
    Ok(present(app, session, outcome, Pending::Shares(plan), notice).await)
}

/// Add what `plan` does to a review. `top` are the permissions that the shared directory
/// will have, if they are not those of now.
pub(super) async fn describe<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    outcome: &mut Outcome,
    plan: &Reviewed,
    host: &Host,
    top: Option<&Permissions>,
) {
    let mut commands: Vec<_> = outcome.command.take().into_iter().collect();
    let mut warnings: Vec<_> = outcome.warning.take().into_iter().collect();
    if let Some(plan) = &plan.samba {
        let difference = plan.difference().join("\n");
        outcome.differences.push((OWN_SHARES, difference));
        commands.extend(plan.commands());
        let effects = samba::effects(app, session, plan, host, top).await;
        outcome.state.extend(effects);
        warnings.extend(samba::warning(plan).map(str::to_owned));
    }
    if let Some(plan) = &plan.exports {
        let difference = plan.difference().join("\n");
        if !difference.is_empty() {
            outcome.differences.push((OWN_EXPORTS, difference));
        }
        commands.extend(exports::commands(plan));
        commands.push(format!("{EXPORTFS} -ra"));
        outcome.state.extend(exports::effects(plan, host));
        warnings.extend(exports::warning(plan));
    }
    outcome.warning = (!warnings.is_empty()).then(|| warnings.join(" "));
    outcome.command = Some(commands.join("\n"));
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
        Pending::RestartNfs(_) | Pending::NfsSettings(_) => Kind::Nfs,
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
        Pending::RestartNfs(_) => ("restart NFS server", "nfs-server"),
        Pending::NfsSettings(_) => ("change NFS server", OWN_NFS_CONF),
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
    let (state, note) = problem::outcome(applied.result.as_ref(), kind, target, app.start());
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
        return Err(app.refuse(visit, outcome, &problem, kind, "").await);
    }
    outcome.message = Some(match &pending {
        Pending::Shares(_) => "The host offers exactly the reviewed shares.".into(),
        Pending::NfsSettings(_) => "The NFS server runs with the new settings.".into(),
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
