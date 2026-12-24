//! NFS exports: the form, the draft and what a review adds.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;

use super::{Ask, DatasetQuery, form_problem, saved};
use crate::view::field::Problem as FormProblem;
use crate::view::page;
use crate::view::share_forms::{self, ExportForm};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier, checkbox};
use crate::workflow::shares::{self as flow, Host};
use zino_core::query::Runner;
use zino_core::share::{Access, Export, ExportPlan};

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
pub(in crate::web) async fn save_export<R: Runner, V: Verifier>(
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
pub(in crate::web) async fn export_line<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _session: WriteSession,
    ValidForm(form): ValidForm<SubmittedExport>,
) -> Response {
    let path = app.mounted_at(&form.dataset).await;
    let line = path.map(|path| form.export(&path));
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
    Ok(saved(&app, session.shape).await)
}

/// What the difference of the file does not show.
pub(super) fn effects(plan: &ExportPlan, host: &Host) -> Vec<String> {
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

pub(super) fn warning(plan: &ExportPlan) -> Option<&'static str> {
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
