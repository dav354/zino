//! The NFS server itself: who is connected, and the draft of its versions and threads.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use super::exports::others;
use super::{Ask, present};
use crate::messages::{Kind, problem};
use crate::preview::{Refusal, Refused, refuse};
use crate::view::nfsd as view;
use crate::view::setting as page;
use crate::view::{Frame, Outcome, Shape, Step};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier, sign_in};
use crate::workflow::Problem;
use crate::workflow::nfsd::{Changes, Host, Setting};
use crate::workflow::shares::Pending;
use zino_core::query::{Runner, SYSTEMCTL};
use zino_core::share::{
    NfsClient, NfsRestart, NfsServer, NfsSettings, NfsSettingsPlan, NfsVersion, OWN_NFS_CONF,
    own_settings,
};

/// The part of the Shares page that waits for the helper, or a page of its own without scripts.
pub(in crate::web) async fn server<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    headers: HeaderMap,
) -> Response {
    let Some(mut visit) = app.visit(&headers) else {
        return sign_in(&headers);
    };
    let part = headers.get("hx-target").is_some_and(|id| id == view::PART);
    if part {
        visit.shape = Shape::Dialog;
    }
    let change = app.share_note(&visit, None).await;
    let draft = match visit.may_change() {
        Ok(()) => app.nfsd.wanted(),
        Err(_) => Changes::new(),
    };
    let host = Host::read(&app.runner, app.socket()).await;
    let host = host.map_err(|denied| problem::access(&denied, Kind::Nfs, "", app.start()));
    let (found, panel) = app.around(&visit).await;
    let path = "/shares/nfs".into();
    let frame = Frame::new(&found, app.site(&visit), path, "NFS server".into(), panel);
    view::server(&found, frame, host, &draft, change.is_ok(), part)
}

fn ask<'a, R, V>(
    app: &'a Arc<App<R, V>>,
    session: &'a WriteSession,
    heading: &str,
) -> Ask<'a, R, V> {
    Ask {
        app,
        session,
        heading: heading.into(),
        dataset: "",
    }
}

/// The server, if its settings can change at all.
async fn host<R: Runner, V: Verifier>(ask: &Ask<'_, R, V>) -> Result<Host, Response> {
    ask.access().await?;
    match Host::read(&ask.app.runner, ask.app.socket()).await {
        Ok(host) => Ok(host),
        Err(denied) => Err(ask.refuse(Problem::Access(denied)).await),
    }
}

async fn setting<R: Runner, V: Verifier>(
    ask: &Ask<'_, R, V>,
    host: &Host,
    name: &str,
) -> Result<Setting, Response> {
    let setting = host.setting(name).ok_or_else(|| {
        let text = "Zino changes no such setting. Nothing was planned.";
        refuse(Refused::NotFound, text.into())
    });
    ask.planned(setting).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Name {
    name: String,
}

const CHANGE: &str = "Change the NFS server";

pub(in crate::web) async fn form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(Name { name }): ValidForm<Name>,
) -> Result<Response, Response> {
    let ask = ask(&app, &session, CHANGE);
    let host = host(&ask).await?;
    let next = setting(&ask, &host, &name).await?;
    let drafted = app.nfsd.wanted().remove(name.as_str());
    Ok(show(&ask, &host, drafted.unwrap_or(next), None, None).await)
}

/// The field of `setting`, or with `text` what was entered instead of a number.
async fn show<R: Runner, V: Verifier>(
    ask: &Ask<'_, R, V>,
    host: &Host,
    setting: Setting,
    text: Option<String>,
    refusal: Option<Refusal>,
) -> Response {
    let value = view::value(host, setting.key(), &ask.app.nfsd.wanted());
    ask.form(refusal, |found, frame, status, problem| {
        let (field, about) = view::field(host, setting, text, problem);
        page::change(found, frame, status, value, field, about)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Submitted {
    name: String,
    /// A box without its mark sends nothing.
    #[serde(default)]
    value: String,
}

/// Check one setting and put it into the draft.
pub(in crate::web) async fn save<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Result<Response, Response> {
    let ask = ask(&app, &session, CHANGE);
    let host = host(&ask).await?;
    let entered = setting(&ask, &host, &form.name).await?.entered(&form.value);
    match host.save(&app.nfsd, entered) {
        Ok(()) if session.visit.shape == Shape::Cell => Ok(cell(&ask, &host, &form.name).await),
        Ok(()) => {
            let mut outcome = Outcome::nfsd("Saved in the draft");
            outcome.message = Some(match app.nfsd.len() {
                0 => "The NFS server is already like this, so the draft is empty.".into(),
                1 => "One change waits for its review. The host is unchanged.".into(),
                count => format!("{count} changes wait for their review. The host is unchanged."),
            });
            outcome.draft = app.nfsd.len() > 0;
            Ok(app.outcome(&session.visit, StatusCode::OK, outcome).await)
        }
        Err(Problem::Planning(why)) => {
            Ok(show(&ask, &host, entered, Some(form.value), Some(why)).await)
        }
        Err(problem) => Err(ask.refuse(problem).await),
    }
}

/// The setting as its cell shows it after its draft changed.
async fn cell<R: Runner, V: Verifier>(ask: &Ask<'_, R, V>, host: &Host, name: &str) -> Response {
    let value = view::value(host, name, &ask.app.nfsd.wanted());
    ask.form(None, |_, frame, _, _| page::saved(frame, value, Vec::new()))
        .await
}

pub(in crate::web) async fn remove<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(Name { name }): ValidForm<Name>,
) -> Result<Response, Response> {
    app.nfsd.remove(&name);
    if session.visit.shape != Shape::Cell {
        return Ok(Redirect::to("/shares/nfs").into_response());
    }
    let ask = ask(&app, &session, CHANGE);
    let host = host(&ask).await?;
    Ok(cell(&ask, &host, &name).await)
}

pub(in crate::web) async fn discard<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _session: WriteSession,
) -> Response {
    app.nfsd.clear();
    Redirect::to("/shares").into_response()
}

pub(in crate::web) async fn review<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
) -> Result<Response, Response> {
    review_draft(&app, &session, None).await
}

/// Review the whole draft against the host as it is now.
pub(super) async fn review_draft<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    notice: Option<Problem>,
) -> Result<Response, Response> {
    let ask = ask(app, session, "Review NFS server");
    let host = host(&ask).await?;
    let draft = app.nfsd.wanted();
    let plan = match host.plan(host.with(&draft)) {
        Ok(plan) => plan,
        Err(problem) => return Err(ask.refuse(problem).await),
    };
    let mut outcome = Outcome::nfsd(ask.heading);
    outcome.step = Some(Step::Review);
    let saved = own_settings(host.files.nfs_conf.as_deref().unwrap_or_default()).flatten();
    outcome
        .differences
        .push((OWN_NFS_CONF.into(), difference(saved.as_ref(), &plan.after)));
    outcome.state = effects(&plan, &host.server);
    outcome.command = Some(format!("{SYSTEMCTL} {}", NfsRestart::ARGS.join(" ")));
    outcome.warning = Some(interruption(Some(&host.server)));
    outcome.message = Some("The helper writes the file, compares it with nfsconf, restarts the server and checks how it runs. If anything differs, it restores the former file.".into());
    let pending = Pending::NfsSettings(plan, draft);
    Ok(present(app, session, outcome, pending, notice).await)
}

/// Removed and added lines of the file.
fn difference(saved: Option<&NfsSettings>, after: &NfsSettings) -> String {
    let before = saved.map(NfsSettings::values);
    let mut lines = Vec::new();
    for (at, (key, wanted)) in after.values().into_iter().enumerate() {
        let now = before.as_ref().map(|before| &before[at].1);
        if now != Some(&wanted) {
            lines.extend(now.map(|now| format!("- {key}={now}")));
            lines.push(format!("+ {key}={wanted}"));
        }
    }
    lines.join("\n")
}

fn effects(plan: &NfsSettingsPlan, server: &NfsServer) -> Vec<String> {
    let (before, after) = (&plan.before, &plan.after);
    let mut lines = Vec::new();
    if before.threads != after.threads {
        lines.push(format!(
            "threads: {} instead of {}",
            after.threads, before.threads
        ));
    }
    let numbers = |versions: Vec<&NfsVersion>| {
        let numbers: Vec<_> = versions.into_iter().map(|v| v.number()).collect();
        numbers.join(", ")
    };
    for (label, some, others) in [
        ("New", &after.versions, &before.versions),
        ("No longer offered", &before.versions, &after.versions),
    ] {
        let changed: Vec<_> = some.difference(others).collect();
        if !changed.is_empty() {
            lines.push(format!("{label}: NFS {}", numbers(changed)));
        }
    }
    let ended = |client: &&NfsClient| {
        let number = format!("4.{}", client.minor);
        let gone = before.versions.difference(&after.versions);
        gone.into_iter().any(|version| version.number() == number)
    };
    let ended = addresses(server, ended);
    if !ended.is_empty() {
        lines.push(format!("Uses a version that ends: {ended}"));
    }
    lines.extend(others(&plan.restart.activated, &plan.restart.ended));
    lines
}

fn addresses(server: &NfsServer, which: impl Fn(&&NfsClient) -> bool) -> String {
    let clients = server.clients.iter().filter(which);
    let addresses: BTreeSet<_> = clients.map(|client| client.address).collect();
    let addresses: Vec<_> = addresses.iter().map(ToString::to_string).collect();
    addresses.join(", ")
}

/// What a restart means for the clients.
pub(super) fn interruption(server: Option<&NfsServer>) -> String {
    let general = "This interrupts every NFS client. Most go on within a second, those with NFS 4.0 can stand still for about two minutes";
    let slow = server.map(|server| addresses(server, |client| client.minor == 0));
    match slow.filter(|slow| !slow.is_empty()) {
        Some(slow) => format!("{general}: {slow}."),
        None => format!("{general}."),
    }
}
