//! The part of the creation form for permissions and shares, and what a review says about them.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;

use crate::preview::{Refusal, Refused, Work, refuse};
use crate::view::Outcome;
use crate::view::share_forms::Sharing;
use crate::web::auth::WriteSession;
use crate::web::shares::{describe, exports, permissions, samba};
use crate::web::{App, Verifier};
use crate::workflow::accounts::Accounts;
use crate::workflow::shares::Host;
use crate::workflow::sharing::{self as flow, Further, Wishes, fresh};
use zino_core::discovery::Discovery;
use zino_core::query::Runner;
use zino_core::share::{Export, SmbShare};

/// The fields of the creation form that are not about the dataset itself.
#[derive(Clone, Default, Deserialize)]
#[serde(try_from = "BTreeMap<String, String>")]
pub(in crate::web) struct Submitted(Wishes);

impl TryFrom<BTreeMap<String, String>> for Submitted {
    type Error = &'static str;

    fn try_from(mut fields: BTreeMap<String, String>) -> Result<Self, Self::Error> {
        let all = fields.clone();
        let permissions = match fields.contains_key("owner") {
            true => Some(permissions::permissions(&mut fields)?),
            false => None,
        };
        let mut take = |name| fields.remove(name).unwrap_or_default();
        let (name, write, read) = (take("share"), take("write"), take("read"));
        let clients = exports::clients(&write, &read);
        // A new form offers it, also one that starts with the name of the share.
        let grant = samba::grant(&mut fields)? || permissions.is_none();
        let (accounts, guests) = samba::access(&mut fields)?;
        if !fields.is_empty() {
            return Err("unknown field");
        }
        let name = name.trim();
        let smb = !name.is_empty() || !accounts.is_empty() || guests.is_some();
        let wishes = Wishes {
            permissions,
            smb: smb.then(|| SmbShare {
                name: name.into(),
                accounts,
                guests,
                ..SmbShare::default()
            }),
            nfs: (!clients.is_empty()).then(|| Export {
                path: String::new(),
                clients,
                asynchronous: false,
                trust_root: false,
                descendants: false,
            }),
            grant,
            fields: all,
        };
        Ok(Self(wishes))
    }
}

impl Submitted {
    /// The wishes for a dataset with this last part of its name, which its share gets too.
    fn named(&self, name: &str) -> Wishes {
        let mut wishes = self.0.clone();
        if let Some(share) = wishes.smb.as_mut().filter(|share| share.name.is_empty()) {
            share.name = name.into();
        }
        wishes
    }
}

/// Fill the form again when the operator returns from `outcome`.
pub(super) fn keep(wishes: &Wishes, outcome: &mut Outcome) {
    if let Some(edit) = &mut outcome.edit {
        let filled = wishes.fields.iter().filter(|(_, value)| !value.is_empty());
        edit.further = filled.map(|(n, v)| (n.clone(), v.clone())).collect();
    }
}

/// What the creation form offers below `dataset`: nothing without a server or the grant for it.
pub(super) async fn offered<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    found: &Discovery,
    dataset: &str,
    submitted: &Submitted,
) -> Option<Sharing> {
    if !found.servers.any() || app.share_access(Some(dataset)).await.is_err() {
        return None;
    }
    let accounts = Accounts::read(&app.runner).await;
    Some(Sharing::new(found.servers, &accounts, &submitted.0))
}

/// Plan what the form asks for beyond the dataset.
pub(super) async fn plan<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    work: &Work,
    submitted: &Submitted,
) -> Result<Option<Planned>, Refusal> {
    let Work::Create { plan, .. } = work else {
        return Ok(None);
    };
    let name = plan.name.rsplit('/').next().unwrap_or_default();
    let wishes = submitted.named(name);
    if !wishes.any() {
        return Ok(None);
    }
    let access = app
        .share_note(&session.visit, Some(&plan.parent.name))
        .await;
    access.map_err(|note| refuse(Refused::Conflict, format!("{note} Nothing was planned.")))?;
    if wishes.shares() {
        flow::waiting(&app.draft)?;
    }
    let (further, host) = flow::plan(&app.runner, plan, &wishes).await?;
    Ok(Some(Planned {
        further,
        wishes,
        host,
    }))
}

pub(super) struct Planned {
    pub(super) further: Further,
    pub(super) wishes: Wishes,
    host: Host,
}

impl Planned {
    /// Add every step after the creation to its review.
    pub(super) async fn describe<R: Runner, V: Verifier>(
        &self,
        app: &Arc<App<R, V>>,
        session: &WriteSession,
        outcome: &mut Outcome,
    ) {
        if let Some(plan) = &self.further.directory {
            let accounts = Accounts::read(&app.runner).await;
            let top = accounts.describe(&plan.after);
            outcome.state.push(format!("Top directory: {top}"));
            if !plan.enable.is_empty() {
                let line = format!("ACLs begin to count in {}.", plan.enable.join(", "));
                outcome.state.push(line);
            }
            let commands = outcome.command.iter_mut();
            commands.for_each(|command| *command += &format!("\n{}", plan.commands()));
        }
        let top = match &self.further.directory {
            Some(plan) => plan.after.clone(),
            None => fresh(),
        };
        if let Some(plan) = &self.further.shares {
            let shares = plan.offered().into_iter();
            let tops = shares.map(|share| (share.path, top.clone()));
            describe(app, session, outcome, plan, &self.host, tops.collect()).await;
        }
        let steps = "What follows the creation is planned again once the filesystem exists. After a failure or a difference from this review, Zino stops and keeps what is done.";
        let message = outcome.message.take().unwrap_or_default();
        outcome.message = Some(format!("{message} {steps}"));
        keep(&self.wishes, outcome);
    }
}
