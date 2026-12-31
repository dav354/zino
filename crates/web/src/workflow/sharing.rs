//! The permissions and shares of a filesystem that the same review creates.
//!
//! They are planned as if the filesystem existed, and again once it does. A plan that differs
//! from the reviewed one never runs.

use std::collections::BTreeMap;
use std::path::Path;

use super::accounts::Accounts;
use super::shares::{self, Draft, Host, NEW, Reviewed, Wanted};
use super::{Applied, Change, Problem, apply};
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::acl::Permissions;
use zino_core::change::{Create, Directory, Owner, Target, inherited_path};
use zino_core::dataset;
use zino_core::query::{Query, Runner};
use zino_core::share::{Export, SmbShare, key};
use zino_helper::{self as helper, Payload};

/// What someone wants beyond the filesystem. The paths are empty until it has one.
#[derive(Clone)]
pub(crate) struct Wishes {
    pub(crate) permissions: Option<Permissions>,
    pub(crate) smb: Option<SmbShare>,
    pub(crate) nfs: Option<Export>,
    /// Whether the directory lets in whom the SMB share names.
    pub(crate) grant: bool,
    /// As the form sent them, to return to it.
    pub(crate) fields: BTreeMap<String, String>,
}

impl Default for Wishes {
    fn default() -> Self {
        Self {
            permissions: None,
            smb: None,
            nfs: None,
            // A new form offers it.
            grant: true,
            fields: BTreeMap::new(),
        }
    }
}

impl Wishes {
    /// The wished permissions, with what the SMB share needs.
    pub(crate) fn top(&self, accounts: &Accounts) -> Permissions {
        let top = self.permissions.clone().unwrap_or_else(fresh);
        let share = self.smb.as_ref().filter(|_| self.grant);
        let more = share.and_then(|share| accounts.letting_in(share, &top));
        more.unwrap_or(top)
    }

    pub(crate) fn shares(&self) -> bool {
        self.smb.is_some() || self.nfs.is_some()
    }

    pub(crate) fn any(&self) -> bool {
        self.shares() || self.permissions.as_ref().is_some_and(|p| *p != fresh())
    }
}

/// The top directory of a new filesystem.
pub(crate) fn fresh() -> Permissions {
    Permissions::plain(Owner {
        uid: 0,
        gid: 0,
        mode: 0o755,
    })
}

/// What runs after the creation.
#[derive(PartialEq)]
pub(crate) struct Further {
    pub(crate) directory: Option<Directory>,
    pub(crate) shares: Option<Reviewed>,
}

/// Plan `wishes` for the filesystem that `create` makes, with the host as it will be then.
pub(crate) async fn plan(
    runner: &impl Runner,
    create: &Create,
    wishes: &Wishes,
) -> Result<(Further, Host), Refusal> {
    let host = Host::read(runner).await?;
    let own = create.mountpoint.clone();
    let path = own.or_else(|| inherited_path(&host.datasets, &create.name));
    let path = path.filter(|_| create.volume.is_none()).ok_or_else(|| {
        refuse(
            Refused::Conflict,
            "Only a filesystem with a mountpoint has permissions and shares. Nothing was planned."
                .into(),
        )
    })?;
    let host = host.with(create, &path);
    let directory = match wishes.top(&Accounts::read(runner).await) {
        after if after != fresh() => Some(directory(runner, create, &path, after).await?),
        _ => None,
    };
    let shares = match wishes.shares() {
        true => Some(host.review(wanted(&host, &path, wishes)?, Vec::new())?),
        false => None,
    };
    let further = Further { directory, shares };
    let requests = further.steps().into_iter().flat_map(|s| s.requests(None));
    if !requests.collect::<Vec<_>>().iter().all(helper::fits) {
        let text = "The permissions and shares do not fit in one request. Nothing was planned.";
        return Err(refuse(Refused::Invalid, text.into()));
    }
    Ok((further, host))
}

async fn directory(
    runner: &impl Runner,
    create: &Create,
    path: &str,
    after: Permissions,
) -> Result<Directory, Refusal> {
    let parent = &create.parent.name;
    let enable = match after.acl {
        None => Vec::new(),
        Some(_) => {
            let types = runner.run(Query::AclTypes(parent.clone())).await;
            let without = dataset::without_acls(types.capture(), parent)
                .map_err(|e| read_failed("the property acltype", e))?;
            // The new filesystem inherits it.
            without
                .first()
                .map(|_| create.name.clone())
                .into_iter()
                .collect()
        }
    };
    let plan = Directory {
        dataset: Target {
            name: create.name.clone(),
            guid: NEW.to_string(),
        },
        mountpoint: path.into(),
        before: fresh(),
        after,
        enable,
    };
    match plan.supported() {
        true => Ok(plan),
        false => Err(refuse(
            Refused::Invalid,
            "Zino cannot give a directory these permissions. Nothing was planned.".into(),
        )),
    }
}

/// The wished shares at `path`, apart from the draft of the host.
fn wanted(host: &Host, path: &str, wishes: &Wishes) -> Result<Wanted, Refusal> {
    let mut wanted = Wanted::default();
    if let Some(share) = &wishes.smb {
        shares::free_name(&Draft::default(), host, "", &share.name)?;
        let share = SmbShare {
            path: path.into(),
            // All shares of Zino have the same options for Mac clients.
            mac: host.saved_smb().iter().any(|share| share.mac),
            ..share.clone()
        };
        wanted.samba.insert(key(&share.name), Some(share));
    }
    if let Some(export) = &wishes.nfs {
        let export = Export {
            path: path.into(),
            ..export.clone()
        };
        wanted.exports.insert(path.into(), Some(export.into()));
    }
    Ok(wanted)
}

impl Further {
    fn steps(&self) -> Vec<shares::Pending> {
        let directory = self.directory.clone();
        let directory = directory.map(|p| shares::Pending::Directory(p, Accounts::default()));
        let shares = self.shares.clone().map(shares::Pending::Shares);
        directory.into_iter().chain(shares).collect()
    }

    /// What each request changes, in order, beginning with the creation.
    pub(crate) fn parts(&self) -> Vec<&'static str> {
        let shares = self.shares.as_ref();
        let parts = [
            (true, "the filesystem"),
            (self.directory.is_some(), "the permissions"),
            (shares.is_some_and(|s| s.samba.is_some()), "the SMB share"),
            (
                shares.is_some_and(|s| s.exports.is_some()),
                "the NFS export",
            ),
        ];
        let there = parts.into_iter().filter(|(there, _)| *there);
        there.map(|(_, name)| name).collect()
    }

    /// Run each step on the new filesystem `name` until one fails or differs from the review.
    pub(crate) async fn run(
        &self,
        runner: &impl Runner,
        socket: &Path,
        person: &str,
        name: &str,
    ) -> Applied<Payload> {
        let mut all = Applied {
            result: Ok(()),
            sent: true,
            completed: 1,
            evidence: Vec::new(),
        };
        for step in self.steps() {
            let result = match again(runner, name, step).await {
                Ok(step) => {
                    let applied = apply(&step, runner, socket, person, None).await;
                    all.completed += applied.completed;
                    all.evidence.extend(applied.evidence);
                    applied.result
                }
                Err(refusal) => Err(Problem::Changed(refusal)),
            };
            if let Err(cause) = result {
                all.result = Err(cause.after(&self.parts(), all.completed));
                break;
            }
        }
        all
    }
}

/// `step` planned with the filesystem that exists by now, if nothing but its GUID is new.
async fn again(
    runner: &impl Runner,
    name: &str,
    step: shares::Pending,
) -> Result<shares::Pending, Option<Refusal>> {
    let unborn = |target: &mut Target| {
        if target.name == name {
            target.guid = NEW.to_string();
        }
    };
    match step {
        shares::Pending::Directory(plan, accounts) => {
            let now = shares::directory(runner, name, plan.after.clone()).await?;
            let mut same = now.clone();
            unborn(&mut same.dataset);
            (same == plan).then_some(shares::Pending::Directory(now, accounts))
        }
        shares::Pending::Shares(plan) => {
            let (now, _) = shares::review(runner, plan.draft.clone()).await?;
            let mut same = now.clone();
            let samba = same.samba.iter_mut().flat_map(|p| p.datasets.values_mut());
            let exports = same
                .exports
                .iter_mut()
                .flat_map(|p| p.datasets.values_mut());
            samba.chain(exports).for_each(unborn);
            (same == plan).then_some(shares::Pending::Shares(now))
        }
        other => Some(other),
    }
    .ok_or(None)
}

/// Why shares of others that wait for their review keep this one back.
pub(crate) fn waiting(draft: &Draft) -> Result<(), Refusal> {
    match draft.len() {
        0 => Ok(()),
        _ => Err(refuse(
            Refused::Conflict,
            "Other changes to shares wait in the draft. Apply or discard them first. Nothing was planned."
                .into(),
        )),
    }
}
