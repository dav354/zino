//! The accounts and groups of the host (ADR 0047).

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;

use super::auth::WriteSession;
use super::shares::present;
use super::{App, ValidForm, Verifier, Visit, problem_status};
use crate::messages::{Kind, problem};
use crate::view::field::Problem as FormProblem;
use crate::view::{self, Frame, Outcome, Step};
use crate::workflow::Problem;
use crate::workflow::accounts::{self as flow, Accounts};
use crate::workflow::shares::Pending;
use zino_core::accounts::{PeopleAction, PeoplePlan};
use zino_core::discovery::Discovery;
use zino_core::query::Runner;
use zino_core::share::AccountAction;

impl<R: Runner, V: Verifier> App<R, V> {
    pub(super) async fn accounts(
        &self,
        visit: &Visit,
        found: &Discovery,
        frame: Frame<'_>,
    ) -> Response {
        let socket = self.socket();
        let known = async {
            let known = flow::accounts(socket).await;
            let known =
                known.map_err(|denied| problem::access(&denied, Kind::Accounts, "", self.start()));
            found.servers.smb.then_some(known)
        };
        let (accounts, known, may_change) = futures_util::future::join3(
            Accounts::read(&self.runner),
            known,
            flow::may_change_people(socket),
        )
        .await;
        let may_change = match visit.may_change() {
            Ok(()) => may_change
                .map_err(|denied| problem::access(&denied, Kind::People, "", self.start())),
            Err(note) => Err(note),
        };
        view::accounts::accounts(found, frame, &accounts, known, may_change, self.start())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PeopleForm {
    action: PeopleAction,
    #[serde(default)]
    name: String,
    group: Option<String>,
}

pub(super) async fn form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<PeopleForm>,
) -> Response {
    if let Err(denied) = flow::may_change_people(Some(&session.socket)).await {
        return refuse(&app, &session, &form, &Problem::Access(denied)).await;
    }
    show(&app, &session, &form, None).await
}

async fn refuse<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    form: &PeopleForm,
    problem: &Problem,
) -> Response {
    let heading = view::accounts::heading(form.action, form.group.as_deref());
    let outcome = Outcome::accounts(heading);
    app.refuse(&session.visit, outcome, problem, Kind::People, "")
        .await
}

async fn show<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    form: &PeopleForm,
    problem: Option<&Problem>,
) -> Response {
    let (found, panel) = app.around(&session.visit).await;
    let site = app.site(&session.visit);
    let group = form.group.as_deref();
    let title = view::accounts::heading(form.action, group);
    let frame = Frame::new(&found, site, "/accounts".into(), title, panel);
    let accounts = Accounts::read(&app.runner).await;
    let status = problem.map_or(StatusCode::OK, problem_status);
    let problem = problem.map(|problem| FormProblem {
        // The form itself is the plan here.
        text: problem::text(problem, Kind::People, "", app.start())
            .replace(" Nothing was planned.", ""),
        code: problem::code(problem),
    });
    let wanted = (form.action, form.name.as_str(), group);
    view::accounts::person(&found, frame, status, &accounts, wanted, problem)
}

pub(super) async fn preview<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<PeopleForm>,
) -> Response {
    let (socket, group) = (Some(session.socket.as_path()), form.group.as_deref());
    let planned = flow::people(&app.runner, socket, form.action, &form.name, group).await;
    let plan = match planned {
        Ok(plan) => plan,
        // Leaving a group has no form.
        Err(problem @ Problem::Planning(_)) if form.action != PeopleAction::Leave => {
            return show(&app, &session, &form, Some(&problem)).await;
        }
        Err(problem) => return refuse(&app, &session, &form, &problem).await,
    };
    let mut outcome = Outcome::accounts(view::accounts::heading(form.action, group));
    outcome.step = Some(Step::Review);
    outcome.state = effect(&plan);
    outcome.command = Some(plan.shown());
    present(&app, &session, outcome, Pending::People(plan), None).await
}

fn effect(plan: &PeoplePlan) -> Vec<String> {
    let name = &plan.name;
    let group = plan.group.as_ref().map_or("", |(group, _)| group);
    match plan.action {
        PeopleAction::CreateAccount => vec![
            format!("{name} can own files and get access to them."),
            "The account cannot sign in to this host. Shares over SMB need an SMB password.".into(),
        ],
        PeopleAction::CreateGroup => vec![format!("{name} has no members yet.")],
        PeopleAction::Join => vec![
            format!("{name} gets every access that {group} has."),
            "Programs that run already notice it after a new sign-in.".into(),
        ],
        PeopleAction::Leave => vec![
            format!("{name} loses the access that only {group} gives."),
            "Programs that run already keep it until they end.".into(),
        ],
    }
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
                .refuse(&session.visit, outcome, &problem, Kind::Accounts, "")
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
