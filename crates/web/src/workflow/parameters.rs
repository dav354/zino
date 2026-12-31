//! Module parameters through one draft for the host, reviewed plans and the helper (ADR 0051).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use super::{Access, Change, Problem};
use crate::locked;
use crate::preview::{Refusal, Refused, read_failed, refuse};
use zino_core::change::Passphrase;
use zino_core::parameter::change::{self, Changes, OWN, ParameterPlan};
use zino_core::parameter::{self, Module};
use zino_core::query::Runner;
use zino_helper::{ParameterOp, ParameterRequest, Payload};

/// Wanted values that nobody applied yet. They end with `serve`.
#[derive(Default)]
pub(crate) struct Draft {
    changes: Mutex<Changes>,
    /// Limits that were entered in percent, each with the bytes that it became.
    typed: Mutex<BTreeMap<String, (String, String)>>,
}

impl Draft {
    pub(crate) fn len(&self) -> usize {
        locked(&self.changes).len()
    }

    pub(crate) fn wanted(&self) -> Changes {
        locked(&self.changes).clone()
    }

    /// The percentage behind a drafted value, unless something else replaced it.
    pub(crate) fn typed(&self, name: &str, value: &str) -> Option<String> {
        let typed = locked(&self.typed);
        let (_, text) = typed.get(name).filter(|(bytes, _)| bytes == value)?;
        Some(text.clone())
    }

    /// Keep the percentage of a limit, or forget it for a size.
    pub(crate) fn remember(&self, name: &str, typed: Option<(String, String)>) {
        let mut all = locked(&self.typed);
        match typed {
            Some(typed) => all.insert(name.into(), typed),
            None => all.remove(name),
        };
    }

    pub(crate) fn remove(&self, name: &str) {
        locked(&self.changes).remove(name);
    }

    pub(crate) fn clear(&self) {
        locked(&self.changes).clear();
    }

    /// Forget what was applied, but not what someone changed again meanwhile.
    pub(crate) fn applied(&self, done: &Changes) {
        locked(&self.changes).retain(|name, value| done.get(name) != Some(value));
    }
}

/// Whether the helper changes parameters. `socket` is `None` when `serve` is read-only.
pub(crate) async fn access(socket: Option<&Path>) -> Result<(), Access> {
    let request = ParameterRequest::new(ParameterOp::MayChange);
    super::ask(socket, &request).await.map(drop)
}

pub(crate) fn refusal(refused: change::Refused) -> Refusal {
    let (kind, text) = match refused {
        change::Refused::Read(error) => return read_failed("the parameters", error),
        change::Refused::Foreign => (
            Refused::Conflict,
            format!(
                "{OWN} was changed by hand, so Zino leaves it alone. Move its lines to another file there first."
            ),
        ),
        change::Refused::BootsFromZfs => (
            Refused::Conflict,
            "This host starts from ZFS. A change also needs a new boot image, which Zino cannot build yet, so it only shows the parameters.".into(),
        ),
        change::Refused::Unchanged => (
            Refused::Conflict,
            "The host already has these values.".into(),
        ),
        change::Refused::Wanted { name, why } => (Refused::Invalid, format!("{name}: {why}")),
    };
    refuse(kind, format!("{text} Nothing was planned."))
}

/// Put one wanted value into the draft, or the end of Zino's own. One that changes nothing leaves
/// the draft.
pub(crate) fn save(
    draft: &Draft,
    module: &Module,
    name: &str,
    value: Option<String>,
) -> Result<(), Refusal> {
    let wanted = Changes::from([(name.to_owned(), value.clone())]);
    match ParameterPlan::inspect(module, &wanted) {
        Ok(_) => locked(&draft.changes).insert(name.into(), value),
        Err(change::Refused::Unchanged) => locked(&draft.changes).remove(name),
        Err(refused) => return Err(refusal(refused)),
    };
    Ok(())
}

/// What the draft changes, and the draft it was planned from.
#[derive(Clone, PartialEq)]
pub(crate) struct Reviewed {
    pub(crate) plan: ParameterPlan,
    pub(crate) draft: Changes,
}

pub(crate) async fn review(runner: &impl Runner, draft: Changes) -> Result<Reviewed, Refusal> {
    let module = parameter::observe(runner).await;
    let plan = ParameterPlan::inspect(&module, &draft).map_err(refusal)?;
    Ok(Reviewed { plan, draft })
}

impl Change for Reviewed {
    type Request = ParameterRequest;

    async fn recheck(
        &self,
        runner: &impl Runner,
        _: &Path,
    ) -> Result<(), (Problem, Option<Payload>)> {
        match review(runner, self.draft.clone()).await {
            Ok(now) if now == *self => Ok(()),
            Ok(_) => Err((Problem::Changed(None), None)),
            Err(refusal) => Err((Problem::Changed(Some(refusal)), None)),
        }
    }

    fn requests(&self, _: Option<Passphrase>) -> Vec<ParameterRequest> {
        let op = ParameterOp::Change(self.plan.clone());
        vec![ParameterRequest::new(op)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_changed_during_apply_stays_in_the_draft() {
        let value = |value: &str| Some(value.to_owned());
        let done = Changes::from([("a".into(), value("1")), ("b".into(), None)]);
        let mut wanted = done.clone();
        wanted.insert("a".into(), value("2"));
        let draft = Draft {
            changes: Mutex::new(wanted),
            ..Draft::default()
        };
        draft.applied(&done);
        assert_eq!(draft.wanted(), Changes::from([("a".into(), value("2"))]));
    }
}
