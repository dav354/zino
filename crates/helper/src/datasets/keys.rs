//! Native key changes run under the dataset grant, with no diagnostics or key output.

use std::collections::BTreeMap;
use std::os::fd::AsRawFd;

use super::{Context, DatasetOperation, Needs, writable};
use crate::{Payload, Reason, Response, Root, WithPassphrase, files};
use zino_core::change::{KeyAction, KeyPlan, KeyState, Passphrase};
use zino_core::dataset;
use zino_core::query::Query;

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
        match run(cx, &self.plan, self.passphrase.as_ref()).await {
            Err(reason) => Response::refused(reason),
            Ok(()) => Response::done(Payload::None),
        }
    }
}

async fn run<R: Root>(
    cx: &Context<'_, R>,
    plan: &KeyPlan,
    passphrase: Option<&Passphrase>,
) -> Result<(), Reason> {
    let (root, grant) = (cx.root, cx.grant);
    let pool = plan.name.split('/').next().unwrap_or(&plan.name);
    let grant_current = |keys: &BTreeMap<String, KeyState>| {
        keys.get(&grant.name)
            .is_some_and(|key| key.guid.to_string() == grant.guid)
    };
    let before = read(root, pool).await?;
    if !grant_current(&before) {
        return Err(Reason::ScopeChanged);
    }
    let current = KeyPlan::inspect(&before, &plan.name, plan.action, &grant.name);
    if current.as_ref() != Ok(plan) {
        return Err(Reason::Stale);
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
    let mount = |command: &str| vec![command.into(), "--".into(), plan.name.clone()];
    let observed = || async { read(root, pool).await.map_err(|_| Reason::Unverified) };
    let failure = |now: &BTreeMap<String, KeyState>| {
        if plan.action != KeyAction::Change && now.get(&plan.name) == Some(&plan.before) {
            Reason::KeyUnchanged
        } else {
            Reason::CommandFailed
        }
    };
    if !cx.connected() {
        return Err(Reason::NotAllowed);
    }
    if plan.unmount() {
        let unmounted = cx.zfs(mount("unmount"), None).await;
        let now = observed().await?;
        if !unmounted {
            return Err(failure(&now));
        }
        let expected = KeyPlan::inspect(&now, &plan.name, plan.action, &grant.name).ok();
        let mut next = plan.clone();
        if let Some(mount) = &mut next.before.mount {
            mount.mounted = false;
        }
        if expected.as_ref() != Some(&next) || !grant_current(&now) || !cx.connected() {
            return Err(Reason::KeyPartlyApplied);
        }
    }
    let success = cx.zfs(args, passphrase).await;
    drop(key_file);
    let now = observed().await?;
    let state = now.get(&plan.name);
    if !success {
        return Err(if plan.unmount() {
            Reason::KeyPartlyApplied
        } else {
            failure(&now)
        });
    }
    let was_mounted =
        plan.action == KeyAction::Change && plan.before.mount.as_ref().is_some_and(|m| m.mounted);
    if state != Some(&plan.expected(was_mounted)) {
        return Err(Reason::Unverified);
    }
    if plan.mount() {
        if !grant_current(&now) || !cx.connected() || !cx.zfs(mount("mount"), None).await {
            return Err(Reason::KeyPartlyApplied);
        }
        if observed().await?.get(&plan.name) != Some(&plan.expected(true)) {
            return Err(Reason::Unverified);
        }
        // Mounting alone does not share it again.
        if plan.share() && (!cx.connected() || !cx.zfs(mount("share"), None).await) {
            return Err(Reason::NotShared);
        }
    }
    Ok(())
}
