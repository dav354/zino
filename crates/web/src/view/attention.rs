//! What needs attention besides the state of the pools: disks, shares, schedules, parameters.

use std::sync::Arc;

use super::pool::{Disks, Heat, names};
use super::{href, schedules, shares, unreadable};
use zino_core::discovery::{Discovery, Vdev};
use zino_core::format::plural;
use zino_core::parameter::Module;
use zino_core::schedule::Schedules;
use zino_core::share::Shares;

/// Something the operator should look at, with the page that shows it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Problem {
    pub(super) title: String,
    pub(super) text: String,
    pub(super) href: String,
    /// What the link opens.
    pub(super) page: &'static str,
}

/// What the dashboard asks the host beside its inventory.
pub(crate) struct Sources {
    pub(crate) shares: Shares,
    pub(crate) schedules: Schedules,
    pub(crate) module: Module,
}

/// The disks of one pool that SMART speaks against.
pub(super) fn disks(pool: &str, root: &Vdev, known: &Disks, heat: &Heat) -> Vec<Problem> {
    let names = names(root, known);
    let bad = names
        .iter()
        .filter(|(guid, _)| heat.findings.contains(guid));
    let problem = |(guid, name): (&u64, &String)| Problem {
        title: format!("{name} in {pool} has SMART findings"),
        text: "It may fail soon. Check the backups and plan to replace it.".into(),
        href: href("/pools/", pool) + "/disks/" + &guid.to_string(),
        page: "disk",
    };
    bad.map(problem).collect()
}

/// The disks of one pool whose SMART values the helper could not read.
pub(super) fn unread(pool: &str, root: &Vdev, known: &Disks, heat: &Heat) -> Option<String> {
    let names = names(root, known);
    let unread = names.iter().filter(|(guid, _)| heat.unread.contains(guid));
    let unread: Vec<_> = unread.map(|(_, name)| name.as_str()).collect();
    let text = format!(
        "Could not read the SMART values of {} in {pool}. The page of each disk says why.",
        unread.join(", ")
    );
    (!unread.is_empty()).then_some(text)
}

/// Everything else that needs attention, and what nobody could read.
pub(super) fn problems(
    found: &Discovery,
    sources: Option<&Arc<Sources>>,
) -> (Vec<Problem>, Vec<String>) {
    let Some(sources) = sources else {
        let waiting = "Shares, schedules and module parameters are still being read. Refresh the page to see what they need.";
        return (Vec::new(), vec![waiting.into()]);
    };
    let Sources {
        shares,
        schedules,
        module,
    } = &**sources;
    let mut notes = Vec::new();
    let mut problems = Vec::new();
    // A host without a server has no shares to read.
    if found.servers.any() {
        let errors = shares.errors.iter();
        notes.extend(errors.map(|(what, error)| unreadable(what, *error)));
        problems.extend(shares::problems(shares, found.datasets.is_ok()));
    }
    let gaps = schedules.gaps.iter();
    notes.extend(gaps.map(|gap| unreadable(gap.what, gap.error)));
    problems.extend(schedules::problems(schedules));
    let errors = [
        (
            module.parameters.as_ref().err(),
            "the parameters of the ZFS module",
        ),
        (module.saved.as_ref(), "the saved values of the parameters"),
    ];
    let errors = errors.into_iter();
    notes.extend(errors.filter_map(|(error, what)| Some(unreadable(what, *error?))));
    problems.extend(parameters(module));
    (problems, notes)
}

/// Saved values that the module does not run with, in one line.
fn parameters(module: &Module) -> Option<Problem> {
    let all = module.parameters.iter().flatten();
    let waiting = all.filter(|parameter| parameter.pending().is_some());
    let names: Vec<_> = waiting.map(|parameter| parameter.name.as_str()).collect();
    let verb = if names.len() == 1 { "waits" } else { "wait" };
    let title = format!(
        "{} {verb} for a restart",
        plural(names.len() as u64, "parameter")
    );
    (!names.is_empty()).then(|| Problem {
        title,
        text: format!(
            "Until then ZFS runs with other values than the saved ones: {}.",
            names.join(", ")
        ),
        href: "/host".into(),
        page: "host",
    })
}
