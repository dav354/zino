//! Native key changes run under the dataset grant. A command that reads a key says nothing.

use std::collections::BTreeMap;
use std::os::fd::AsRawFd;

use super::{Context, DatasetOperation, Needs, writable};
use crate::shares::Failure;
use crate::{Reason, Response, Root, WithPassphrase, files};
use zino_core::change::{KeyAction, KeyPlan, KeyState, Passphrase};
use zino_core::dataset;
use zino_core::query::Query;
use zino_system::host::Secret;

async fn read(root: &impl Root, pool: &str) -> Result<BTreeMap<String, KeyState>, Reason> {
    dataset::keys(root.read(Query::Keys(pool.into())).await.capture(), pool)
        .map_err(|_| Reason::StatusFailed)
}

impl DatasetOperation for WithPassphrase<KeyPlan> {
    fn needs(&self) -> Option<Needs<'_>> {
        let plan = &self.plan;
        // Every dataset sharing the key changes with it, so all of them must be granted.
        (plan.supported() && self.passphrase_fits(plan.needs_passphrase())).then(|| {
            let members = plan.members.iter().map(|member| member.name.as_str());
            writable(std::iter::once(plan.name.as_str()).chain(members).collect())
        })
    }

    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        run(cx, &self.plan, self.passphrase.as_ref()).await.into()
    }
}

async fn run<R: Root>(
    cx: &Context<'_, R>,
    plan: &KeyPlan,
    passphrase: Option<&Passphrase>,
) -> Result<(), Failure> {
    let (root, grant) = (cx.root, cx.grant);
    let pool = plan.name.split('/').next().unwrap_or(&plan.name);
    let grant_current = |keys: &BTreeMap<String, KeyState>| {
        keys.get(&grant.name)
            .is_some_and(|key| key.guid.to_string() == grant.guid)
    };
    let before = read(root, pool).await?;
    if !grant_current(&before) {
        return Err(Reason::ScopeChanged.into());
    }
    let current = KeyPlan::inspect(&before, &plan.name, plan.action, &grant.name);
    if current.as_ref() != Ok(plan) {
        return Err(Reason::Stale.into());
    }
    let mut args = plan.args();
    let key_file = match (plan.action, plan.file()) {
        (KeyAction::Load, Some(path)) => Some(files::key_file(path)?),
        _ => None,
    };
    if let Some(file) = &key_file {
        // Override only this invocation with the validated inode, not the configured location.
        args.splice(
            1..1,
            [
                "-L".into(),
                format!(
                    "file:///proc/{}/fd/{}",
                    std::process::id(),
                    file.as_raw_fd()
                ),
            ],
        );
    }
    let on = |command: &str, name: &str| vec![command.into(), "--".into(), name.into()];
    let observed = || async { read(root, pool).await.map_err(|_| Reason::Unverified) };
    let failure = |now: &BTreeMap<String, KeyState>| {
        if plan.action != KeyAction::Change && now.get(&plan.name) == Some(&plan.before) {
            Reason::KeyUnchanged
        } else {
            Reason::CommandFailed
        }
    };
    if !cx.connected() {
        return Err(Reason::NotAllowed.into());
    }
    if plan.unmount() {
        let unmounted = cx.zfs(on("unmount", &plan.name), Secret::Nothing).await;
        let now = observed().await;
        if let Err(native) = unmounted {
            let reason = now.map_or_else(|unread| unread, |now| failure(&now));
            return Err(Failure::from(reason).telling(native));
        }
        let now = now?;
        let expected = KeyPlan::inspect(&now, &plan.name, plan.action, &grant.name).ok();
        let mut next = plan.clone();
        if let Some(mount) = &mut next.before.mount {
            mount.mounted = false;
        }
        if expected.as_ref() != Some(&next) || !grant_current(&now) || !cx.connected() {
            return Err(Reason::KeyPartlyApplied.into());
        }
    }
    let secret = match (&key_file, passphrase) {
        (Some(_), _) => Secret::InFile,
        (None, Some(passphrase)) => Secret::Given(passphrase),
        (None, None) => Secret::Nothing,
    };
    let wrote = cx.zfs(args, secret).await;
    drop(key_file);
    let now = observed().await;
    if let Err(native) = wrote {
        let reason = match now {
            Err(unread) => unread,
            Ok(_) if plan.unmount() => Reason::KeyPartlyApplied,
            Ok(now) => failure(&now),
        };
        return Err(Failure::from(reason).telling(native));
    }
    let mut now = now?;
    let state = now.get(&plan.name);
    let was_mounted =
        plan.action == KeyAction::Change && plan.before.mount.as_ref().is_some_and(|m| m.mounted);
    if state != Some(&plan.expected(was_mounted)) {
        return Err(Reason::Unverified.into());
    }
    // The key is loaded. Whatever goes wrong from here on names what is left.
    let mounts = plan.mounts();
    for (index, (name, _)) in mounts.iter().enumerate() {
        let left = |reason| Failure {
            refused: mounts[index..].iter().map(|(n, _)| (*n).into()).collect(),
            ..Failure::from(reason)
        };
        let ready = grant_current(&now) && plan.loaded(&now, name, false) && cx.connected();
        if !ready {
            return Err(left(Reason::KeyPartlyApplied));
        }
        // The rest may lie inside this one, so nothing follows a failure.
        if let Err(native) = cx.zfs(on("mount", name), Secret::Nothing).await {
            return Err(left(Reason::KeyPartlyApplied).telling(native));
        }
        now = observed().await.map_err(left)?;
        if !plan.loaded(&now, name, true) {
            return Err(left(Reason::Unverified));
        }
    }
    // Mounting alone does not share them again.
    let shared = mounts.iter().filter(|(_, mount)| mount.shared);
    let shared: Vec<_> = shared.map(|(name, _)| *name).collect();
    for (index, name) in shared.iter().enumerate() {
        let wrote = match cx.connected() {
            true => cx.zfs(on("share", name), Secret::Nothing).await,
            false => Err(None),
        };
        if let Err(native) = wrote {
            return Err(Failure {
                reason: Reason::NotShared,
                refused: shared[index..].iter().map(|n| (*n).into()).collect(),
                native,
            });
        }
    }
    Ok(())
}
