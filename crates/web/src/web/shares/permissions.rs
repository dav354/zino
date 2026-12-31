//! Who may use the files of a filesystem (ADR 0047).

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::response::Response;
use serde::Deserialize;

use super::{Ask, named, present};
use crate::preview::{self, Refusal};
use crate::view::share_forms::{self, DirectoryForm};
use crate::view::{Frame, Outcome, Step};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier, checkbox};
use crate::workflow::accounts::Accounts;
use crate::workflow::shares::{self as flow, Host, Pending};
use zino_core::acl::Permissions;
use zino_core::change::Owner;
use zino_core::discovery::Discovery;
use zino_core::query::Runner;

pub(in crate::web) async fn directory_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<DirectoryQuery>,
) -> Result<Response, Response> {
    let ask = ask_owner(&app, &session, &form.dataset);
    ask.access().await?;
    let mut wanted = None;
    if form.proposed {
        let host = ask.planned(Host::read(&app.runner).await).await?;
        let (path, _) = ask.planned(host.mounted(&form.dataset)).await?;
        let (accounts, draft) = (Accounts::read(&app.runner).await, app.draft.wanted());
        let plan = host.letting_in(&app.runner, &accounts, &draft, &path).await;
        wanted = plan.map(|plan| plan.after);
    }
    show_directory(&ask, wanted, None).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct DirectoryQuery {
    dataset: String,
    /// Start from what the shares in the draft need.
    #[serde(default, deserialize_with = "checkbox")]
    proposed: bool,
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
    refusal: Option<Refusal>,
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
    Ok(ask.form(refusal, show).await)
}

/// Accounts and groups with an entry of their own have a field each.
#[derive(Deserialize)]
#[serde(try_from = "BTreeMap<String, String>")]
pub(in crate::web) struct SubmittedPermissions {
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
        let dataset = fields.remove("dataset").ok_or("a field is missing")?;
        let wanted = permissions(&mut fields)?;
        match fields.is_empty() {
            true => Ok(Self { dataset, wanted }),
            false => Err("unknown field"),
        }
    }
}

/// Take the permissions out of the fields of a form.
pub(in crate::web) fn permissions(
    fields: &mut BTreeMap<String, String>,
) -> Result<Permissions, &'static str> {
    let keep_group = match fields.remove("keep_group").as_deref() {
        None => 0,
        Some("on") => 0o2000,
        Some(_) => return Err("not a checkbox"),
    };
    let mut take = |name| fields.remove(name).ok_or("a field is missing");
    let number = |text: &str| text.parse().map_err(|_| "not a number");
    let (uid, gid) = (number(&take("owner")?)?, number(&take("group")?)?);
    let bits = |text: &str| right(text).map(u32::from).ok_or("unknown right");
    let (group, others) = (bits(&take("group_right")?)?, bits(&take("others_right")?)?);
    let mut entries = |kind| {
        let mut entries = BTreeMap::new();
        for (id, value) in named(fields, kind) {
            let id: u32 = number(&id)?;
            if !value.is_empty() {
                entries.insert(id, right(&value).ok_or("unknown right")?);
            }
        }
        Ok::<_, &str>(entries)
    };
    let (mut users, groups) = (entries("user:")?, entries("group:")?);
    // It would never count.
    users.remove(&uid);
    let mode = keep_group | 0o700 | group << 3 | others;
    Ok(Permissions::granting(
        Owner { uid, gid, mode },
        users,
        groups,
    ))
}

pub(in crate::web) async fn preview_directory<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<SubmittedPermissions>,
) -> Result<Response, Response> {
    let ask = ask_owner(&app, &session, &form.dataset);
    ask.access().await?;
    let plan = match flow::directory(&app.runner, &form.dataset, form.wanted.clone()).await {
        Ok(plan) => plan,
        Err(why) => {
            return show_directory(&ask, Some(form.wanted), Some(why)).await;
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
    outcome.warning = preview::running_system(&app.runner, &form.dataset);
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
