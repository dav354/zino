//! Shares through one draft for the host, reviewed plans and the helper (ADR 0033).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use super::{Access, Change, Problem};
use crate::locked;
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::accounts::Names;
use zino_core::change::{Directory, Owner, Passphrase, Target};
use zino_core::dataset::{self, Dataset, DatasetKind, Sharing};
use zino_core::query::{Query, Runner};
use zino_core::reason::Reason;
use zino_core::share::{
    self, Changes, Export, ExportPlan, Files, OWN_EXPORTS, OWN_SHARES, Reading, SAMBA, own_exports,
};
use zino_helper::{self as helper, Grant, Payload, ShareOp, ShareRequest, Unreachable};

/// Wanted changes that nobody applied yet. They end with `serve`.
#[derive(Default)]
pub(crate) struct Draft(Mutex<Changes>);

impl Draft {
    pub(crate) fn len(&self) -> usize {
        locked(&self.0).len()
    }

    pub(crate) fn changes(&self) -> Changes {
        locked(&self.0).clone()
    }

    pub(crate) fn wanted(&self, path: &str) -> Option<Option<Export>> {
        locked(&self.0).get(path).cloned()
    }

    fn set(&self, path: String, wanted: Option<Export>) {
        locked(&self.0).insert(path, wanted);
    }

    fn drop(&self, path: &str) {
        locked(&self.0).remove(path);
    }

    pub(crate) fn clear(&self) {
        locked(&self.0).clear();
    }

    /// Forget what was applied, but not what someone changed again meanwhile.
    pub(crate) fn applied(&self, changes: &Changes) {
        locked(&self.0).retain(|path, wanted| changes.get(path) != Some(wanted));
    }
}

/// The helper's grants if it changes shares. `socket` is `None` when `serve` is read-only.
pub(crate) async fn access(socket: Option<&Path>) -> Result<Vec<Grant>, Access> {
    let socket = socket.ok_or(Access::ServeReadOnly)?;
    let reply = helper::call(socket, &ShareRequest::new(ShareOp::Scope))
        .await
        .map_err(|unreachable| match unreachable {
            Unreachable::NotRunning => Access::NotRunning,
            Unreachable::NoAnswer => Access::NoAnswer,
        })?;
    if reply.result == Err(Reason::UnsupportedVersion) {
        return Err(Access::Outdated);
    }
    if reply.read_only {
        return Err(Access::HelperReadOnly);
    }
    match (reply.result, reply.evidence) {
        (Err(reason), _) => Err(Access::Refused(reason)),
        (Ok(()), Payload::Scope(grants)) => Ok(grants),
        _ => Err(Access::NoScope),
    }
}

/// Everything that decides about an export, read once.
pub(crate) struct Host {
    pub(crate) files: Files,
    pub(crate) datasets: BTreeMap<String, Dataset>,
    native: BTreeMap<String, Sharing>,
}

impl Host {
    pub(crate) async fn read(runner: &impl Runner) -> Result<Self, Refusal> {
        let (files, datasets, native) = futures_util::future::join3(
            runner.share_files(),
            runner.run(Query::DatasetList),
            runner.run(Query::Sharing),
        )
        .await;
        Ok(Self {
            files,
            datasets: dataset::list(datasets.capture()).map_err(|e| read_failed("datasets", e))?,
            native: dataset::sharing(native.capture())
                .map_err(|e| read_failed("the OpenZFS sharing properties", e))?,
        })
    }

    fn plan(&self, changes: &Changes) -> Result<ExportPlan, share::Refused> {
        let reading = Reading {
            files: &self.files,
            datasets: &self.datasets,
            native: &self.native,
        };
        ExportPlan::inspect(&reading, changes)
    }

    /// Where `dataset` is mounted and which GUID it has.
    pub(crate) fn mounted(&self, dataset: &str) -> Result<(String, u64), Refusal> {
        let found = self.datasets.get(dataset).ok_or_else(|| {
            refuse(
                Refused::NotFound,
                format!("Dataset {dataset} is not in the current reading. Nothing was planned."),
            )
        })?;
        match &found.kind {
            DatasetKind::Filesystem {
                mounted: true,
                mountpoint,
            } if mountpoint.value.starts_with('/') => Ok((mountpoint.value.clone(), found.guid)),
            _ => Err(refuse(
                Refused::Conflict,
                format!(
                    "{dataset} is not mounted by OpenZFS. Mount it first. Nothing was planned."
                ),
            )),
        }
    }

    /// Zino's export of `path`, if it has one.
    pub(crate) fn saved(&self, path: &str) -> Option<Export> {
        let files = self.files.exports.as_ref().ok()?;
        own_exports(files)?.into_iter().find(|e| e.path == path)
    }

    /// The mounted filesystems below `path`, which clients see as empty directories.
    pub(crate) fn below(&self, path: &str) -> Vec<&str> {
        let below = |(name, dataset): (&'_ String, &'_ Dataset)| match &dataset.kind {
            DatasetKind::Filesystem {
                mounted: true,
                mountpoint,
            } => {
                let rest = mountpoint.value.strip_prefix(path.trim_end_matches('/'))?;
                (rest.len() > 1 && rest.starts_with('/')).then_some(())?;
                self.datasets
                    .get_key_value(name)
                    .map(|(name, _)| name.as_str())
            }
            _ => None,
        };
        self.datasets.iter().filter_map(below).collect()
    }
}

pub(crate) fn refusal(why: share::Refused) -> Refusal {
    match why {
        share::Refused::Read(error) => read_failed("the NFS exports", error),
        share::Refused::Foreign => refuse(
            Refused::Conflict,
            format!(
                "{OWN_EXPORTS} was changed by hand, so Zino leaves it alone. Move its lines to another file in /etc/exports.d first. Nothing was planned."
            ),
        ),
        share::Refused::Unchanged => refuse(
            Refused::Conflict,
            "The exports are already like this. Nothing was planned.".into(),
        ),
        share::Refused::NotIncluded => refuse(
            Refused::Conflict,
            format!(
                "Samba does not read {OWN_SHARES} yet. Add `include = {OWN_SHARES}` as the last line of [global] in {SAMBA}. Nothing was planned."
            ),
        ),
        share::Refused::Wanted(why) => {
            refuse(Refused::Invalid, format!("{why} Nothing was planned."))
        }
    }
}

/// Put one wanted export into the draft, or its end. One that changes nothing leaves the draft.
pub(crate) fn save(
    draft: &Draft,
    host: &Host,
    path: &str,
    wanted: Option<Export>,
) -> Result<(), Refusal> {
    match host.plan(&Changes::from([(path.to_owned(), wanted.clone())])) {
        Ok(_) => draft.set(path.into(), wanted),
        Err(share::Refused::Unchanged) => draft.drop(path),
        Err(why) => return Err(refusal(why)),
    }
    Ok(())
}

/// A change waiting for Apply.
pub(crate) enum Pending {
    /// With the draft it was planned from.
    Exports(ExportPlan, Changes),
    Directory(Directory, Accounts),
}

/// The names behind the numbers of a review.
#[derive(Default)]
pub(crate) struct Accounts {
    pub(crate) users: Names,
    pub(crate) groups: Names,
}

impl Accounts {
    /// Without `getent` there are only numbers.
    pub(crate) async fn read(runner: &impl Runner) -> Self {
        let (users, groups) =
            futures_util::future::join(runner.run(Query::Users), runner.run(Query::Groups)).await;
        Self {
            users: Names::parse(users.capture()).unwrap_or_default(),
            groups: Names::parse(groups.capture()).unwrap_or_default(),
        }
    }

    pub(crate) fn describe(&self, owner: Owner) -> String {
        format!(
            "owner {}, group {}, mode {:04o}",
            self.users.label(owner.uid),
            self.groups.label(owner.gid),
            owner.mode
        )
    }
}

/// Plan the whole draft with the host it was read from.
pub(crate) async fn exports(
    runner: &impl Runner,
    changes: &Changes,
) -> Result<(ExportPlan, Host), Refusal> {
    let host = Host::read(runner).await?;
    let plan = host.plan(changes).map_err(refusal)?;
    Ok((plan, host))
}

/// The top directory of `dataset` as it is now.
pub(crate) async fn top(
    runner: &impl Runner,
    dataset: &str,
) -> Result<(Target, String, Owner), Refusal> {
    let host = Host::read(runner).await?;
    let (mountpoint, guid) = host.mounted(dataset)?;
    let owner = runner
        .owner(mountpoint.clone())
        .await
        .map_err(|e| read_failed("the owner of its top directory", e))?;
    let target = Target {
        name: dataset.into(),
        guid: guid.to_string(),
    };
    Ok((target, mountpoint, owner))
}

pub(crate) async fn directory(
    runner: &impl Runner,
    dataset: &str,
    after: Owner,
) -> Result<Directory, Refusal> {
    let (dataset, mountpoint, before) = top(runner, dataset).await?;
    let plan = Directory {
        dataset,
        mountpoint,
        before,
        after,
    };
    if plan.supported() {
        Ok(plan)
    } else {
        Err(refuse(
            Refused::Invalid,
            "Owner, group and permissions are already like this. Nothing was planned.".into(),
        ))
    }
}

impl Change for Pending {
    type Request = ShareRequest;

    async fn recheck(
        &self,
        runner: &impl Runner,
        _socket: &Path,
    ) -> Result<(), (Problem, Option<Payload>)> {
        let same = match self {
            Self::Exports(plan, draft) => exports(runner, draft).await.map(|(now, _)| now == *plan),
            Self::Directory(plan, _) => directory(runner, &plan.dataset.name, plan.after)
                .await
                .map(|now| now == *plan),
        };
        match same {
            Ok(true) => Ok(()),
            Ok(false) => Err((Problem::Changed(None), None)),
            Err(refusal) => Err((Problem::Changed(Some(refusal)), None)),
        }
    }

    fn requests(&self, _passphrase: Option<Passphrase>) -> Vec<ShareRequest> {
        vec![ShareRequest::new(match self {
            Self::Exports(plan, _) => ShareOp::Exports(plan.clone()),
            Self::Directory(plan, _) => ShareOp::Directory(plan.clone()),
        })]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zino_core::dataset::{Property, Source};

    #[test]
    fn a_change_made_during_apply_stays_in_the_draft() {
        let export = |write| Export {
            path: "/srv".into(),
            clients: vec![share::Access {
                who: "*".into(),
                write,
            }],
            asynchronous: false,
            trust_root: false,
            descendants: false,
        };
        let draft = Draft::default();
        draft.set("/srv".into(), Some(export(false)));
        draft.set("/opt".into(), None);
        let applying = draft.changes();
        draft.set("/srv".into(), Some(export(true)));
        draft.applied(&applying);
        assert_eq!(draft.len(), 1);
        assert_eq!(draft.wanted("/srv"), Some(Some(export(true))));
        draft.clear();
        assert_eq!(draft.len(), 0);
    }

    #[test]
    fn a_host_tells_what_is_mounted_and_saved() {
        let filesystem = |at: &str, mounted| Dataset {
            guid: 7,
            used_bytes: 0,
            available_bytes: 0,
            referenced_bytes: 0,
            kind: DatasetKind::Filesystem {
                mounted,
                mountpoint: Property {
                    value: at.into(),
                    source: Source::Default,
                },
            },
        };
        let export = |path: &str| Export {
            path: path.into(),
            clients: vec![share::Access {
                who: "*".into(),
                write: false,
            }],
            asynchronous: false,
            trust_root: false,
            descendants: false,
        };
        let own = share::write_exports(&[export("/srv"), export("/srv-old")]);
        let host = Host {
            files: Files {
                exports: Ok(vec![(OWN_EXPORTS.into(), own)]),
                ..Files::default()
            },
            datasets: BTreeMap::from([
                ("a".into(), filesystem("/", true)),
                ("b".into(), filesystem("/srv", true)),
                ("b/in".into(), filesystem("/srv/in", true)),
                ("b/off".into(), filesystem("/srv/off", false)),
                ("c".into(), filesystem("/srv-old", true)),
                ("d".into(), filesystem("legacy", true)),
            ]),
            native: BTreeMap::new(),
        };
        assert_eq!(host.mounted("b").ok(), Some(("/srv".into(), 7)));
        for name in ["b/off", "d", "none"] {
            assert!(host.mounted(name).is_err(), "{name}");
        }
        assert_eq!(host.saved("/srv-old"), Some(export("/srv-old")));
        assert_eq!(host.saved("/srv/in"), None);
        assert_eq!(host.below("/srv"), ["b/in"]);
        assert_eq!(host.below("/"), ["b", "b/in", "c"]);
    }
}
