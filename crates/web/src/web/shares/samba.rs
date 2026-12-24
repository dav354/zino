//! Samba shares: the form, the draft and what a review adds.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;

use super::{Ask, form_problem, saved};
use crate::view::field::Problem as FormProblem;
use crate::view::page;
use crate::view::share_forms::{self, SmbForm};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier};
use crate::workflow::accounts::{self as people, Accounts};
use crate::workflow::shares::{self as flow, Host};
use zino_core::query::Runner;
use zino_core::share::{Access, SmbChanges, SmbPlan, SmbShare, key};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct ShareQuery {
    dataset: String,
    /// Empty for a new share.
    #[serde(default)]
    share: String,
}

/// `share` is the name before the change. Each account has its own field.
#[derive(Deserialize)]
#[serde(try_from = "BTreeMap<String, String>")]
pub(in crate::web) struct SubmittedShare {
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

pub(in crate::web) async fn smb_form<R: Runner, V: Verifier>(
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
pub(in crate::web) async fn save_smb<R: Runner, V: Verifier>(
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
pub(in crate::web) async fn smb_text<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _session: WriteSession,
    ValidForm(form): ValidForm<SubmittedShare>,
) -> Response {
    let commands = match app.mounted_at(&form.dataset).await {
        Some(path) if !form.accounts.is_empty() => form.share(&path).text(),
        _ => String::new(),
    };
    page(
        StatusCode::OK,
        &crate::view::property::Commands { commands },
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct NameForm {
    share: String,
}

pub(in crate::web) async fn remove_smb<R: Runner, V: Verifier>(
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

/// Who loses the connection, and who gets less than the share promises.
pub(super) async fn effects<R: Runner, V: Verifier>(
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
    let known = people::accounts(Some(&session.socket)).await;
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
