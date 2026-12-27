//! Samba shares: the form, the draft and what a review adds.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;

use super::{Ask, form_problem, named, saved};
use crate::view::field::Problem as FormProblem;
use crate::view::page;
use crate::view::share_forms::{self, SmbForm};
use crate::web::auth::WriteSession;
use crate::web::{App, ValidForm, Verifier};
use crate::workflow::accounts::{self as people, Accounts};
use crate::workflow::shares::{self as flow, Host};
use zino_core::acl::Permissions;
use zino_core::dataset;
use zino_core::query::{Query, Runner};
use zino_core::share::{self, Access, SmbChanges, SmbPlan, SmbShare, Versions, key};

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
    guests: Option<bool>,
    versions: Option<Versions>,
    mac: bool,
    time_machine: Option<u32>,
}

/// Whether someone may write, or `None` without any access.
fn right(value: &str) -> Result<Option<bool>, &'static str> {
    match value {
        "none" => Ok(None),
        "read" => Ok(Some(false)),
        "write" => Ok(Some(true)),
        _ => Err("unknown right"),
    }
}

impl TryFrom<BTreeMap<String, String>> for SubmittedShare {
    type Error = &'static str;

    fn try_from(mut fields: BTreeMap<String, String>) -> Result<Self, Self::Error> {
        let mut take = |name| fields.remove(name).ok_or("a field is missing");
        let (dataset, share, name) = (take("dataset")?, take("share")?, take("name")?);
        let versions = fields.remove("versions").unwrap_or_default();
        let versions = match versions.split_once(':') {
            None if versions.is_empty() => None,
            Some((clock @ ("local" | "utc"), format)) => Some(Versions {
                format: format.into(),
                local: clock == "local",
            }),
            _ => return Err("unknown pattern"),
        };
        let mac = match fields.remove("mac").as_deref() {
            None => false,
            Some("on") => true,
            Some(_) => return Err("unknown value"),
        };
        let limit = fields.remove("time_machine").unwrap_or_default();
        let time_machine = match limit.trim() {
            "" => None,
            // The check of the share explains what is wrong with 0.
            limit => Some(limit.parse().unwrap_or(0)),
        };
        let (accounts, guests) = access(&mut fields)?;
        if !fields.is_empty() {
            return Err("unknown field");
        }
        Ok(Self {
            dataset,
            share,
            name: name.trim().into(),
            accounts,
            guests,
            versions,
            mac,
            time_machine,
        })
    }
}

/// Take who may use a share out of the fields of a form, and what guests may do.
pub(in crate::web) fn access(
    fields: &mut BTreeMap<String, String>,
) -> Result<(Vec<Access>, Option<bool>), &'static str> {
    let guests = right(&fields.remove("guests").unwrap_or("none".into()))?;
    let mut accounts = Vec::new();
    for (who, value) in named(fields, "access:") {
        if let Some(write) = right(&value)? {
            accounts.push(Access { who, write });
        }
    }
    if guests.is_some() {
        accounts.sort_by_key(|account| account.write);
    }
    Ok((accounts, guests))
}

impl SubmittedShare {
    fn share(&self, path: &str) -> SmbShare {
        SmbShare {
            name: self.name.clone(),
            path: path.into(),
            accounts: self.accounts.clone(),
            guests: self.guests,
            versions: self.versions.clone(),
            mac: self.mac,
            time_machine: self.time_machine,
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
    let wanted = app.draft.wanted();
    let mac = flow::drafted_smb(&wanted, &host).values().any(|s| s.mac);
    let mut draft = wanted.samba;
    let share = if form.share.is_empty() {
        let mut waiting = draft.into_values().flatten();
        waiting.find(|share| share.path == path)
    } else {
        let at = key(&form.share);
        let saved = || host.saved_smb().into_iter().find(|s| key(&s.name) == at);
        draft.remove(&at).unwrap_or_else(saved)
    };
    // Saving it must not change the options for Mac clients of the other shares.
    let foreign = || {
        let share = host.foreign_smb(&form.share, &path)?.share;
        Some(SmbShare { mac, ..share })
    };
    let share = share.or_else(foreign);
    let former = share.as_ref().map(|share| share.name.clone());
    let share = share.unwrap_or_else(|| SmbShare {
        name: form.dataset.rsplit('/').next().unwrap_or_default().into(),
        path,
        mac,
        ..SmbShare::default()
    });
    let former = former.unwrap_or(form.share);
    Ok(show_smb(&ask, &host, &former, &share, None).await)
}

async fn show_smb<R: Runner, V: Verifier>(
    ask: &Ask<'_, R, V>,
    host: &Host,
    former: &str,
    share: &SmbShare,
    problem: Option<(StatusCode, FormProblem)>,
) -> Response {
    let snapshots = Query::Snapshots(ask.dataset.into());
    let (accounts, snapshots) = futures_util::future::join(
        Accounts::read(&ask.app.runner),
        ask.app.runner.run(snapshots),
    )
    .await;
    // A form without them still offers everything else.
    let snapshots = dataset::snapshots(snapshots.capture(), ask.dataset, false).unwrap_or_default();
    let below = host.below(&share.path);
    ask.form(problem, |found, frame, status, problem| {
        let foreign = host.foreign_smb(former, &share.path);
        let form = SmbForm::new(ask.dataset, former, share, &accounts, foreign, problem)
            .with_versions(share, &snapshots, &below);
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
    match free
        .and_then(|()| flow::gone(&host, &form.share, &path))
        .and_then(|()| flow::save_smb(&app.draft, &host, changes))
    {
        Ok(()) => Ok(saved(&app, &session.visit).await),
        Err(why) => Ok(show_smb(&ask, &host, &form.share, &share, Some(form_problem(why))).await),
    }
}

/// The section that the form would write, unchecked.
pub(in crate::web) async fn smb_text<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _session: WriteSession,
    ValidForm(form): ValidForm<SubmittedShare>,
) -> Response {
    let commands = match app.mounted_at(&form.dataset).await {
        Some(path) if !form.accounts.is_empty() || form.guests.is_some() => {
            form.share(&path).text()
        }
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
    Ok(saved(&app, &session.visit).await)
}

/// Who loses the connection, and who gets less than the share promises.
pub(super) async fn effects<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    plan: &SmbPlan,
    host: &Host,
    top: Option<&Permissions>,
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
    options(plan, host, &mut lines);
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
        let directory = match top {
            Some(top) => Ok(top.clone()),
            None => app.runner.permissions(share.path.clone()).await,
        };
        let Ok(directory) = directory else {
            continue;
        };
        let guests = accounts.guests(&directory);
        if let (Some(write), Some((readable, writable))) = (share.guests, guests)
            && (!readable || write && !writable)
        {
            lines.push(format!(
                "Guests may {} the share {}, but the permissions of {} do not allow it. Change them with Owner and permissions.",
                if write { "write to" } else { "read" },
                share.name,
                share.path
            ));
        }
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

/// What guests, former versions and the options for Mac clients bring along.
fn options(plan: &SmbPlan, host: &Host, lines: &mut Vec<String>) {
    let samba = host.configuration();
    let changes = plan.changes();
    let wanted: Vec<_> = changes.values().flatten().collect();
    for share in &wanted {
        let name = &share.name;
        if let Some(write) = share.guests {
            let may = if write { "read and change" } else { "read" };
            lines.push(format!(
                "Everyone in the network can {may} the files of {name} without a password."
            ));
        }
        if share.versions.is_some() {
            lines.push(format!(
                "Everyone who can read {name} also sees former versions of its files, and files deleted since."
            ));
        }
        let below = host.below(&share.path);
        if share.versions.is_some() && !below.is_empty() {
            lines.push(format!(
                "Former versions of files in {} do not open through {name}.",
                below.join(", ")
            ));
        }
    }
    if wanted.iter().any(|share| share.guests.is_some()) && !share::takes_guests(samba) {
        lines.push(
            "Samba still refuses guests: [global] in smb.conf needs map to guest = Bad User."
                .into(),
        );
    }
    let modules = |share: &&&SmbShare| share.mac || share.versions.is_some();
    if let (Some(_), Some(global)) = (wanted.iter().find(modules), share::global_modules(samba)) {
        lines.push(format!(
            "The changed shares no longer use the modules of [global]: {global}."
        ));
    }
    if wanted.iter().any(|share| share.mac) {
        let others = share::without_mac(samba, &[&plan.before[..], &plan.after].concat());
        if !others.is_empty() {
            lines.push(format!(
                "macOS can behave unpredictably, because these shares of other files lack its options: {}.",
                others.join(", ")
            ));
        }
    }
    let target = wanted.iter().any(|share| share.time_machine.is_some());
    if target && !host.files.avahi_runs {
        lines.push(
            "Macs do not find the Time Machine target by themselves, because avahi-daemon is not running."
                .into(),
        );
    }
}

pub(super) fn warning(plan: &SmbPlan) -> Option<&'static str> {
    let changes = plan.changes();
    let guests = changes.values().flatten().filter_map(|share| share.guests);
    guests.max().map(|write| match write {
        true => "Without a password, everyone in the network can change files.",
        false => "Without a password, everyone in the network can read files.",
    })
}
