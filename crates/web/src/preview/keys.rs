//! Unprivileged review of a key change. No key material is needed to plan.

use super::{Refusal, Refused, Work, read_failed, refuse, shell};
use zino_core::change::{KeyAction, KeyPlan};
use zino_core::dataset::{self, DatasetName};
use zino_core::query::{Query, Runner};

pub(crate) async fn preview(
    runner: &impl Runner,
    name: &str,
    action: KeyAction,
    grant: &str,
) -> Result<Work, Refusal> {
    let dataset = DatasetName::parse(name)
        .filter(|name| name.within(grant))
        .ok_or_else(|| {
            refuse(
                Refused::Invalid,
                "Use an exact dataset name inside the helper's grant. Nothing was planned.".into(),
            )
        })?;
    let pool = dataset.as_str().split('/').next().unwrap_or(name);
    let reading = runner.run(Query::Keys(pool.into())).await;
    let state =
        dataset::keys(reading.capture(), pool).map_err(|e| read_failed("encryption state", e))?;
    KeyPlan::inspect(&state, name, action, grant)
        .map(Work::Key)
        .map_err(|why| refuse(Refused::Conflict, format!("{why} Nothing was planned.")))
}

pub(super) fn commands(plan: &KeyPlan) -> String {
    let command = |command: &str| shell(&[command.into(), "--".into(), plan.name.clone()]);
    let mut args = plan.args();
    if plan.action == KeyAction::Load && plan.file().is_some() {
        args.splice(1..1, ["-L".into(), "file://<validated key file>".into()]);
    }
    let native = shell(&args);
    if plan.share() {
        format!("{native}\n{}\n{}", command("mount"), command("share"))
    } else if plan.mount() {
        format!("{native}\n{}", command("mount"))
    } else if plan.unmount() {
        format!("{}\n{native}", command("unmount"))
    } else {
        native
    }
}

pub(super) fn effect(plan: &KeyPlan) -> Vec<String> {
    let state = match plan.action {
        KeyAction::Load if plan.share() => "locked → key loaded, filesystem mounted and shared",
        KeyAction::Load if plan.mount() => "locked → key loaded and filesystem mounted",
        KeyAction::Load => "locked → key loaded (no mount)",
        KeyAction::Unload if plan.unmount() => "mounted → unmounted and locked",
        KeyAction::Unload => "loaded → locked",
        KeyAction::Change => "loaded → new passphrase, key remains loaded",
    };
    let mut lines = vec![format!("{}: {state}", plan.name)];
    lines.extend(
        plan.members
            .iter()
            .map(|member| format!("{} uses this encryption root", member.name)),
    );
    lines
}

pub(super) fn explain(plan: &KeyPlan) -> &'static str {
    match plan.action {
        KeyAction::Load if plan.file().is_some() => {
            "Only the configured local key file will be used. The helper validates it without reading the contents."
        }
        KeyAction::Load => "Enter the passphrase at Apply. It is not part of this plan.",
        KeyAction::Unload => {
            "A busy filesystem cannot be unmounted. Keep the key available before locking the dataset."
        }
        KeyAction::Change => {
            "Enter the new passphrase at Apply. OpenZFS changes the key needed to unlock the dataset without rewriting its data. Losing the passphrase means losing access to the data."
        }
    }
}
