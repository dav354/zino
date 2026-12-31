//! Plan property changes and say what they mean.

use std::collections::BTreeMap;

use super::{Refusal, Refused, missing, read_failed, refuse};
use crate::messages::source;
use zino_core::change::PropertyAction as Action;
use zino_core::change::{PropertyChange, Row, Setting, in_subtree};
use zino_core::dataset::{self};
use zino_core::format::{self, iec, size_bytes};
use zino_core::query::{Query, Runner};
use zino_core::zpool::ReadError;

/// What fits instead of a size that is no record size.
fn nearest(setting: Setting, value: &str) -> Option<String> {
    let bytes = size_bytes(value).filter(|_| setting == Setting::Recordsize)?;
    let fits = |n: &u64| setting.canonical(&n.to_string()).is_some();
    let sizes = (0..u64::BITS).map(|power| 1 << power).filter(fits);
    let below = sizes.clone().take_while(|n| *n < bytes).last();
    let near = [below, sizes.clone().find(|n| *n > bytes)];
    let near: Vec<_> = near.into_iter().flatten().map(format::size).collect();
    Some(format!(
        "The record size must be a power of two. Nearest to {value}: {}.",
        near.join(" and ")
    ))
}

/// Why `value` cannot be planned, with what the property takes.
pub(crate) fn unsupported(setting: Setting, value: &str) -> String {
    if let Some(text) = nearest(setting, value) {
        return text;
    }
    let takes = match setting {
        Setting::Compression => "off, on, lz4 or zstd",
        Setting::Atime => "on or off",
        Setting::Sync => "standard, always or disabled",
        Setting::Recordsize => "a power of two such as 16K, 128K or 1M",
        _ => "a whole number of bytes, a size such as 500G or 1.5T, or none",
    };
    format!(
        "{value:?} is not a supported value for {}. It takes {takes}.",
        setting.name()
    )
}

/// The settable properties `query` reads, with the default quotas of `dataset` as far as
/// this OpenZFS has them.
pub(crate) async fn readable(
    runner: &impl Runner,
    query: Query,
    dataset: &str,
) -> Result<BTreeMap<String, dataset::Settable>, ReadError> {
    let mut settable = dataset::settable(runner.run(query).await.capture())?;
    if !settable.contains_key(dataset) {
        return Ok(settable);
    }
    let quotas = runner.run(Query::DefaultQuotas(dataset.into())).await;
    match dataset::add_default_quotas(&mut settable, quotas.capture()) {
        // OpenZFS before 2.4 does not know them, so they are not offered.
        Ok(()) | Err(ReadError::UnsupportedOption) => Ok(settable),
        Err(error) => Err(error),
    }
}

/// The settable properties of every dataset, once `dataset` is among them.
pub(crate) async fn settable(
    runner: &impl Runner,
    dataset: &str,
) -> Result<BTreeMap<String, dataset::Settable>, Refusal> {
    let settable = readable(runner, Query::Settable, dataset)
        .await
        .map_err(|e| read_failed("dataset properties", e))?;
    if !settable.contains_key(dataset) {
        return Err(missing(dataset));
    }
    Ok(settable)
}

/// Plan every change of `dataset` from one reading. Among several, those that
/// change nothing are left out.
pub async fn properties(
    runner: &impl Runner,
    dataset: &str,
    wanted: Vec<(Setting, Action)>,
) -> Result<Vec<PropertyChange>, Refusal> {
    let several = wanted.len() > 1;
    // Among several changes a refusal must say which one it is about.
    let about = |setting: Setting, refusal: Refusal| match several {
        true if !refusal.problem.contains(setting.name()) => Refusal {
            problem: format!("{}: {}", setting.name(), refusal.problem),
            ..refusal
        },
        _ => refusal,
    };
    let mut checked = Vec::new();
    let mut unsupported = Vec::new();
    for (setting, action) in wanted {
        match (supported(setting, action.clone()), action) {
            (Ok(action), _) => checked.push((setting, action)),
            // The form sends back a value in effect that Zino does not offer.
            (Err(refusal), Action::Set(value)) => {
                unsupported.push((setting, value, about(setting, refusal)));
            }
            (Err(refusal), _) => return Err(about(setting, refusal)),
        }
    }
    let settable = settable(runner, dataset).await?;
    let mut plans = Vec::new();
    let mut unchanged = None;
    for (setting, value, refusal) in unsupported {
        let now = settable[dataset].values.get(&setting);
        if !now.is_some_and(|now| now.source == dataset::Source::Local && now.value == value) {
            return Err(refusal);
        }
        unchanged = Some(Action::Set(value));
    }
    for (setting, action) in checked {
        let plan = property(&settable, dataset, setting, action).map_err(|r| about(setting, r))?;
        if plan.changes() {
            plans.push(plan);
        } else {
            unchanged = Some(plan.action);
        }
    }
    if plans.is_empty() {
        let text = match unchanged {
            Some(Action::Reset) => "There are no local overrides to reset. Nothing was planned.",
            Some(_) => "The dataset already has this value and source. Nothing was planned.",
            None => "No change was chosen. Nothing was planned.",
        };
        return Err(refuse(Refused::Conflict, text.into()));
    }
    quota_fits(runner, &settable, &plans)
        .await
        .map_err(|r| about(Setting::Quota, r))?;
    Ok(plans)
}

/// OpenZFS takes no quota below `used`, which counts snapshots and children, but one equal to
/// it (`dsl_dir_set_quota_check`). Without a reading of `used` the decision stays with it.
async fn quota_fits(
    runner: &impl Runner,
    settable: &BTreeMap<String, dataset::Settable>,
    plans: &[PropertyChange],
) -> Result<(), Refusal> {
    let Some(plan) = plans.iter().find(|plan| plan.setting == Setting::Quota) else {
        return Ok(());
    };
    let quota: u64 = plan
        .action
        .value()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let found = dataset::find(|query| runner.run(query), &plan.dataset).await;
    match found {
        Ok(Some(now))
            if (1..now.used_bytes).contains(&quota) && now.guid == settable[&plan.dataset].guid =>
        {
            Err(refuse(
                Refused::Conflict,
                format!(
                    "{} is already used. Nothing was planned.",
                    iec(now.used_bytes)
                ),
            ))
        }
        _ => Ok(()),
    }
}

/// The action with a canonical value, if `setting` allows it.
pub(super) fn supported(setting: Setting, action: Action) -> Result<Action, Refusal> {
    let bad = |text: String| refuse(Refused::Invalid, text);
    Ok(match action {
        Action::Set(v) => Action::Set(
            setting
                .canonical(&v)
                .ok_or_else(|| bad(unsupported(setting, &v)))?,
        ),
        Action::Inherit | Action::Reset if !setting.inheritable() => {
            return Err(bad(format!(
                "{} is cleared with none, never inherited.",
                setting.name()
            )));
        }
        inherited => inherited,
    })
}

pub(super) fn property(
    settable: &BTreeMap<String, dataset::Settable>,
    dataset: &str,
    setting: Setting,
    action: Action,
) -> Result<PropertyChange, Refusal> {
    let plan = PropertyChange::plan(settable, dataset, setting, action).ok_or_else(|| {
        refuse(
            Refused::Invalid,
            match setting.sourceless() {
                true => format!("{} needs a filesystem and OpenZFS 2.4.", setting.name()),
                false => format!("{} does not apply to this dataset type.", setting.name()),
            },
        )
    })?;
    if plan.ambiguous() {
        return Err(refuse(
            Refused::Conflict,
            "A received or temporary value affects this property. Zino does not guess the outcome. Nothing was planned.".into(),
        ));
    }
    Ok(plan)
}

/// A native value in its shortest exact form: sizes with units and an unset limit as `none`.
pub(crate) fn display(setting: Setting, value: &str) -> String {
    match value.parse() {
        Ok(0) if !setting.inheritable() => "none".into(),
        Ok(bytes) => format::size(bytes),
        Err(_) => value.into(),
    }
}

pub(crate) fn shown(setting: Setting, row: &Row) -> String {
    let value = match setting {
        limit if !limit.inheritable() && row.value == "0" => "none".into(),
        Setting::Compression | Setting::Atime | Setting::Sync => row.value.clone(),
        _ => row
            .value
            .parse()
            .map_or(row.value.clone(), |n| format!("{} ({n} bytes)", iec(n))),
    };
    format!("{value} ({})", source(&row.source))
}

pub(super) fn property_effect(plan: &PropertyChange) -> Vec<String> {
    let setting = plan.setting;
    let mut lines = Vec::new();
    if let Some(target) = plan.target() {
        let (value, source) = plan.expected();
        let after = Row {
            value: value.unwrap_or_else(|| "the default value".into()),
            source,
            ..target.clone()
        };
        let expected = shown(setting, &after);
        if plan.action == Action::Reset {
            return plan
                .subtree()
                .map(|row| format!("{}: {} → {expected}", row.name, shown(setting, row)))
                .collect();
        }
        lines.push(format!(
            "{}: {} → {expected}",
            plan.dataset,
            shown(setting, target)
        ));
    }
    let affected = plan.affected();
    for row in plan
        .rows
        .iter()
        .filter(|r| r.name != plan.dataset && in_subtree(&r.name, &plan.dataset))
    {
        let note = if affected.contains(&row) {
            "follows the change"
        } else if setting.inheritable() {
            "unchanged, keeps its own value"
        } else {
            "unchanged"
        };
        lines.push(format!("{}: {}, {note}", row.name, shown(setting, row)));
    }
    lines
}

pub(super) fn property_meaning(plan: &PropertyChange) -> String {
    let effect = match plan.setting {
        Setting::Compression => {
            "Only data written afterwards uses the new compression; existing blocks are not recompressed."
        }
        Setting::Atime => "Controls whether reads update file access times.",
        Setting::Sync => {
            "Decides when a write that a program wants on stable storage counts as done. It takes effect at once, also for open files."
        }
        Setting::Recordsize => {
            "Applies to files created afterwards; existing files keep their record size."
        }
        Setting::Quota => {
            "A hard limit on the space this dataset, its descendants and their snapshots can use. Writes fail once it is reached."
        }
        Setting::Reservation => {
            "Guarantees space to this dataset and its descendants. It counts against the pool and ancestor quotas, and differs from refreservation."
        }
        Setting::DefaultUserQuota => {
            "Limits the space each user can own in this filesystem, except users with a quota of their own. Child datasets have their own limits."
        }
        Setting::DefaultGroupQuota => {
            "Limits the space each group can own in this filesystem, except groups with a quota of their own. Child datasets have their own limits."
        }
    };
    match plan.action.value() {
        Some("none") if plan.setting.sourceless() => format!("{effect} none removes it."),
        Some("none") => {
            format!("{effect} none removes it; OpenZFS then reports a local value of 0.")
        }
        _ => effect.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_record_size_names_the_nearest() {
        let text = |value| unsupported(Setting::Recordsize, value);
        assert!(text("100K").ends_with("Nearest to 100K: 64K and 128K."));
        assert!(text("0").ends_with("Nearest to 0: 512."));
        assert!(text("1T").ends_with("Nearest to 1T: 16M."));
        assert!(text("big").contains("a power of two such as"));
        assert!(unsupported(Setting::Quota, "x").contains("500G"));
    }
}
