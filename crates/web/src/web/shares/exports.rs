//! NFS exports: the form, the draft and what a review adds.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;

use super::{Ask, DatasetQuery, form_problem, nfsd, present, saved};
use crate::view::field::Problem as FormProblem;
use crate::view::share_forms::{self, ExportForm};
use crate::view::{Outcome, Step, page};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier, checkbox};
use crate::workflow::shares::{self as flow, Host, Pending};
use zino_core::format::quote;
use zino_core::query::{Runner, SYSTEMCTL};
use zino_core::share::{Access, Export, ExportPlan, NfsRestart, Offer};

/// One host or network per line.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct SubmittedExport {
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
    #[serde(default, deserialize_with = "checkbox")]
    programs: bool,
}

/// The hosts and networks that may write and those that may only read.
pub(in crate::web) fn clients(write: &str, read: &str) -> Vec<Access> {
    let clients = |text: &str, write| {
        let names = text.split_whitespace().map(str::to_owned);
        names.map(|who| Access { who, write }).collect::<Vec<_>>()
    };
    [clients(write, true), clients(read, false)].concat()
}

impl SubmittedExport {
    fn offer(&self, path: &str) -> Offer {
        Offer {
            export: Export {
                path: path.into(),
                clients: clients(&self.write, &self.read),
                asynchronous: self.asynchronous,
                trust_root: self.trust_root,
                descendants: self.descendants,
            },
            programs: self.programs,
        }
    }
}

pub(in crate::web) async fn export_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<DatasetQuery>,
) -> Result<Response, Response> {
    let ask = ask_export(&app, &session, &form.dataset);
    ask.access().await?;
    let host = ask.planned(Host::read(&app.runner).await).await?;
    let (path, _) = ask.planned(host.mounted(&form.dataset)).await?;
    let wanted = app.draft.wanted().exports.remove(&path);
    let saved = || {
        let export = host.saved(&path)?;
        let programs = export.writable() && host.programs(&form.dataset);
        Some(Offer { export, programs })
    };
    let offer = wanted.unwrap_or_else(saved);
    let foreign = || Some(Offer::from(host.foreign_export(&path)?.share));
    let offer = offer.or_else(foreign).unwrap_or_else(|| {
        Offer::from(Export {
            path: path.clone(),
            clients: Vec::new(),
            asynchronous: false,
            trust_root: false,
            descendants: false,
        })
    });
    Ok(show_export(&ask, &host, &offer, None).await)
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
    offer: &Offer,
    problem: Option<(StatusCode, FormProblem)>,
) -> Response {
    ask.form(problem, |found, frame, status, problem| {
        let below = host.below(&offer.export.path);
        let foreign = host.foreign_export(&offer.export.path);
        let form = ExportForm::new(ask.dataset, offer, &below, foreign, problem);
        share_forms::export(found, frame, status, form)
    })
    .await
}

/// Check one export and put it into the draft.
pub(in crate::web) async fn save_export<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<SubmittedExport>,
) -> Result<Response, Response> {
    let ask = ask_export(&app, &session, &form.dataset);
    ask.access().await?;
    let host = ask.planned(Host::read(&app.runner).await).await?;
    let (path, _) = ask.planned(host.mounted(&form.dataset)).await?;
    let offer = form.offer(&path);
    match flow::save(&app.draft, &host, &path, Some(offer.clone())) {
        Ok(()) => Ok(saved(&app, &session.visit).await),
        Err(why) => Ok(show_export(&ask, &host, &offer, Some(form_problem(why))).await),
    }
}

/// The line that the form would write, unchecked.
pub(in crate::web) async fn export_line<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _session: WriteSession,
    ValidForm(form): ValidForm<SubmittedExport>,
) -> Response {
    let path = app.mounted_at(&form.dataset).await;
    let line = path.map(|path| form.offer(&path).export);
    let line = line.filter(|export| !export.clients.is_empty());
    let commands = line.map(|export| export.line()).unwrap_or_default();
    page(
        StatusCode::OK,
        &crate::view::property::Commands { commands },
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::web) struct PathForm {
    path: String,
}

pub(in crate::web) async fn remove<R: Runner, V: Verifier>(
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
    Ok(saved(&app, &session.visit).await)
}

/// Review a restart of the NFS server. No change to an export brings one along.
pub(in crate::web) async fn restart<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
) -> Result<Response, Response> {
    let ask = Ask {
        app: &app,
        session: &session,
        heading: "Restart NFS server".into(),
        dataset: "",
    };
    ask.access().await?;
    let plan = ask.planned(flow::restart_nfs(&app.runner).await).await?;
    let mut outcome = Outcome::shares(ask.heading);
    outcome.step = Some(Step::Review);
    outcome.command = Some(format!("{SYSTEMCTL} {}", NfsRestart::ARGS.join(" ")));
    outcome.state = others(&plan.activated, &plan.ended);
    let server = flow::nfs_server(app.socket()).await.ok();
    outcome.warning = Some(nfsd::interruption(server.as_ref()));
    Ok(present(&app, &session, outcome, Pending::RestartNfs(plan), None).await)
}

/// What changes on the filesystems before the server offers them.
pub(super) fn commands(plan: &ExportPlan) -> impl Iterator<Item = String> {
    let line = |args: Vec<String>| {
        let args: Vec<_> = args.iter().map(|arg| quote(arg)).collect();
        format!("zfs {}", args.join(" "))
    };
    plan.commands().into_iter().map(line)
}

/// What the difference of the file does not show.
pub(super) fn effects(plan: &ExportPlan, host: &Host) -> Vec<String> {
    let mut lines = Vec::new();
    if !host.files.nfsd_runs {
        lines.push("The NFS server is not running. It offers the exports once it starts.".into());
    }
    if !plan.settings.is_empty() {
        lines.push(
            "setuid and devices change first. They stay changed if the server refuses the exports."
                .into(),
        );
    }
    let changes = plan.changes();
    let wanted: Vec<_> = changes.values().flatten().map(|o| &o.export).collect();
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
    lines.extend(others(&plan.activated, &plan.ended));
    lines
}

/// What changes because the server loads every file.
pub(super) fn others(activated: &[String], ended: &[String]) -> Vec<String> {
    let activated = activated.iter();
    let activated = activated.map(|export| format!("Also becomes active: {export}"));
    let ended = ended.iter();
    let ended = ended.map(|export| format!("Ends, because no file defines it: {export}"));
    activated.chain(ended).collect()
}

pub(super) fn warning(plan: &ExportPlan) -> Option<String> {
    let changes = plan.changes();
    let any = |risk: fn(&Offer) -> bool| changes.values().flatten().any(risk);
    let risks = [
        (
            any(|offer| offer.export.trust_root),
            "Root on a client can read and change every file.",
        ),
        (
            any(|offer| offer.export.asynchronous),
            "A crash of this host can lose data that clients count as saved.",
        ),
        (
            plan.programs.values().any(|on| *on),
            "Clients can leave programs that run on this host with the rights of another account.",
        ),
    ];
    let texts: Vec<_> = risks.iter().filter(|risk| risk.0).map(|r| r.1).collect();
    (!texts.is_empty()).then(|| texts.join(" "))
}
