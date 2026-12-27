//! The NFS server itself: who is connected, and the form for its versions and threads.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde::Deserialize;

use super::exports::others;
use super::{Ask, form_problem, present};
use crate::messages::{Kind, problem};
use crate::view::nfsd::{self as view, SettingsForm};
use crate::view::{Frame, Outcome, Shape, Step};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier, checkbox, sign_in};
use crate::workflow::Problem;
use crate::workflow::shares::{self as flow, Pending};
use zino_core::query::{Runner, SYSTEMCTL};
use zino_core::share::{
    Configured, NfsClient, NfsRestart, NfsServer, NfsSettings, NfsSettingsPlan, NfsVersion,
    OWN_NFS_CONF, own_settings,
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
    let server = flow::nfs_server(app.socket()).await;
    let server = server.map_err(|denied| problem::access(&denied, Kind::Nfs, "", app.start()));
    let (found, panel) = app.around(&visit).await;
    let path = "/shares/nfs".into();
    let frame = Frame::new(&found, app.site(&visit), path, "NFS server".into(), panel);
    view::server(&found, frame, server, part)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct Submitted {
    threads: String,
    #[serde(default, deserialize_with = "checkbox")]
    vers3: bool,
    #[serde(default, rename = "vers4.0", deserialize_with = "checkbox")]
    vers4_0: bool,
    #[serde(default, rename = "vers4.1", deserialize_with = "checkbox")]
    vers4_1: bool,
    #[serde(default, rename = "vers4.2", deserialize_with = "checkbox")]
    vers4_2: bool,
}

impl Submitted {
    fn settings(&self) -> NfsSettings {
        let on = [self.vers3, self.vers4_0, self.vers4_1, self.vers4_2];
        let versions = NfsVersion::ALL.into_iter().zip(on);
        NfsSettings {
            // Zero is refused with the range that is possible.
            threads: self.threads.trim().parse().unwrap_or(0),
            versions: versions.filter(|(_, on)| *on).map(|(v, _)| v).collect(),
        }
    }
}

fn ask<'a, R, V>(app: &'a Arc<App<R, V>>, session: &'a WriteSession) -> Ask<'a, R, V> {
    Ask {
        app,
        session,
        heading: "NFS server settings".into(),
        dataset: "",
    }
}

pub(in crate::web) async fn form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
) -> Result<Response, Response> {
    let ask = ask(&app, &session);
    ask.access().await?;
    let server = match flow::nfs_server(app.socket()).await {
        Ok(server) => server,
        Err(denied) => return Err(ask.refuse(Problem::Access(denied)).await),
    };
    let files = app.runner.share_files().await.nfs_conf.unwrap_or_default();
    let configured = Configured::read(&files);
    Ok(show(&ask, server.settings.with(&configured), &configured, None).await)
}

async fn show<R: Runner, V: Verifier>(
    ask: &Ask<'_, R, V>,
    settings: NfsSettings,
    configured: &Configured,
    problem: Option<(StatusCode, crate::view::field::Problem)>,
) -> Response {
    ask.form(problem, |found, frame, status, problem| {
        let form = SettingsForm::new(&settings, configured, problem);
        view::settings(found, frame, status, form)
    })
    .await
}

pub(in crate::web) async fn preview<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Result<Response, Response> {
    let ask = ask(&app, &session);
    ask.access().await?;
    let wanted = form.settings();
    let planned = flow::nfs_settings(&app.runner, &session.socket, wanted.clone()).await;
    let (plan, server) = match planned {
        Ok(planned) => planned,
        Err(Problem::Planning(why)) => {
            let files = app.runner.share_files().await.nfs_conf.unwrap_or_default();
            let configured = Configured::read(&files);
            return Ok(show(&ask, wanted, &configured, Some(form_problem(why))).await);
        }
        Err(problem) => return Err(ask.refuse(problem).await),
    };
    let files = app.runner.share_files().await.nfs_conf.unwrap_or_default();
    let mut outcome = Outcome::shares(ask.heading);
    outcome.step = Some(Step::Review);
    let saved = own_settings(&files).flatten();
    outcome
        .differences
        .push((OWN_NFS_CONF, difference(saved.as_ref(), &plan.after)));
    outcome.state = effects(&plan, &server);
    outcome.command = Some(format!("{SYSTEMCTL} {}", NfsRestart::ARGS.join(" ")));
    outcome.warning = Some(interruption(Some(&server)));
    outcome.message = Some("The helper writes the file, compares it with nfsconf, restarts the server and checks how it runs. If anything differs, it restores the former file.".into());
    Ok(present(&app, &session, outcome, Pending::NfsSettings(plan), None).await)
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
            "Threads: {} instead of {}",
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
