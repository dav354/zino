//! What needs attention besides the state of the pools: disks, shares, schedules, parameters.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::dashboard::{self, Check};
use super::pool::{Disks, Heat, names};
use super::{Moment, href, reading, schedules, shares, unreadable};
use zino_core::discovery::{Discovery, Vdev};
use zino_core::format::{plural, unix};
use zino_core::parameter::Module;
use zino_core::schedule::Schedules;
use zino_core::seen::{Missing, Muted, Seen};
use zino_core::share::Shares;
use zino_core::task::Facts;

/// How much a problem hurts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Severity {
    /// Data is damaged or no longer protected as planned, or work that protects it failed.
    Error,
    Warning,
}

impl Severity {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// The kinds of problems, so that one place decides about their severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Trouble {
    /// A pool that is not `ONLINE`: whether a disk failed or redundancy is lost.
    Pool {
        hurt: bool,
    },
    /// A pool that was imported before and is not now.
    Missing,
    /// Files or metadata that ZFS could not read.
    Damage,
    Checkpoint,
    Space,
    /// A disk that SMART speaks against but that still works.
    Findings,
    /// A schedule: whether its work failed, or only did not happen as planned.
    Schedule {
        failed: bool,
    },
    Share,
    Parameters,
}

impl Trouble {
    pub(super) fn severity(self) -> Severity {
        match self {
            Self::Missing
            | Self::Damage
            | Self::Pool { hurt: true }
            | Self::Schedule { failed: true } => Severity::Error,
            Self::Pool { hurt: false }
            | Self::Schedule { failed: false }
            | Self::Checkpoint
            | Self::Space
            | Self::Findings
            | Self::Share
            | Self::Parameters => Severity::Warning,
        }
    }
}

/// Something the operator should look at, with the page that shows it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Problem {
    pub(super) trouble: Trouble,
    pub(super) title: String,
    pub(super) text: String,
    pub(super) href: String,
    /// What the link opens.
    pub(super) page: &'static str,
    /// All that makes this problem what it is. One that got worse has another key, so that a
    /// muted warning does not hide it.
    pub(super) key: String,
}

impl Problem {
    /// The key of its warning, which also changes with the severity.
    pub(super) fn key(&self) -> String {
        format!("{}:{}", self.trouble.severity().name(), self.key)
    }
}

/// What the dashboard asks the host beside its inventory.
pub(crate) struct Sources {
    pub(crate) shares: Shares,
    pub(crate) schedules: Schedules,
    pub(crate) module: Module,
}

/// The same with what Zino knows from before.
pub(crate) struct Beside<'a> {
    /// `None` until the first answer.
    pub(crate) sources: Option<&'a Arc<Sources>>,
    pub(crate) missing: Vec<Missing>,
    /// For the warnings that somebody muted.
    pub(crate) seen: &'a Seen,
}

/// A pool that was imported before.
pub(super) struct Gone {
    pub(super) name: String,
    pub(super) guid: u64,
    pub(super) seen: Moment,
    pub(super) away: bool,
    pub(super) replaced: bool,
}

impl Gone {
    fn new(pool: &Missing) -> Self {
        Self {
            name: pool.name.clone(),
            guid: pool.guid,
            seen: pool.at.into(),
            away: pool.away,
            replaced: pool.replaced,
        }
    }
}

/// The disks of one pool that SMART speaks against.
fn disks(pool: &str, root: &Vdev, known: &Disks, heat: &Heat) -> Vec<Problem> {
    let names = names(root, known);
    let bad = names
        .iter()
        .filter_map(|(guid, name)| Some((guid, name, heat.findings.get(guid)?)));
    let problem = |(guid, name, findings): (&u64, &String, &String)| Problem {
        trouble: Trouble::Findings,
        key: format!("smart:{guid}:{findings}"),
        title: format!("{name} in {pool} has SMART findings"),
        text: "It may fail soon. Check the backups and plan to replace it.".into(),
        href: href("/pools/", pool) + "/disks/" + &guid.to_string(),
        page: "disk",
    };
    bad.map(problem).collect()
}

/// The disks of one pool whose SMART values the helper could not read.
fn unread(pool: &str, root: &Vdev, known: &Disks, heat: &Heat) -> Option<String> {
    let names = names(root, known);
    let unread = names.iter().filter(|(guid, _)| heat.unread.contains(guid));
    let unread: Vec<_> = unread.map(|(_, name)| name.as_str()).collect();
    let text = format!(
        "Could not read the SMART values of {} in {pool}. The page of each disk says why.",
        unread.join(", ")
    );
    (!unread.is_empty()).then_some(text)
}

/// Everything that needs attention, as the dashboard lists it.
pub(crate) struct List {
    /// Failed probes of the host, with their names.
    pub(super) checks: Vec<(String, Check)>,
    /// Pools that were here before, and those of them that come and go.
    pub(super) missing: Vec<Gone>,
    pub(super) away: Vec<Gone>,
    pub(super) problems: Vec<Problem>,
    /// Those that somebody muted, each with its end.
    pub(super) muted: Vec<(Problem, Muted, Moment)>,
    /// What could not be read, so that nobody takes its silence for health.
    pub(super) unread: Vec<String>,
    /// Whether the sources beside the pools have not answered yet.
    pub(super) waiting: bool,
}

/// How many errors and warnings the list has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Count {
    errors: usize,
    warnings: usize,
}

impl Count {
    /// The class for its color; empty if there is nothing.
    pub(super) fn class(self) -> &'static str {
        match self {
            Self { errors: 1.., .. } => Severity::Error.name(),
            Self { warnings: 1.., .. } => Severity::Warning.name(),
            _ => "",
        }
    }

    pub(super) fn text(self) -> String {
        let parts = [(self.errors, "error"), (self.warnings, "warning")];
        let parts = parts.into_iter().filter(|(count, _)| *count > 0);
        let parts: Vec<_> = parts.map(|(n, noun)| plural(n as u64, noun)).collect();
        parts.join(", ")
    }
}

impl List {
    pub(crate) fn new(
        found: &Discovery,
        facts: &BTreeMap<String, Facts>,
        disks_of: &Disks,
        heat: &Heat,
        beside: &Beside<'_>,
    ) -> Self {
        let gone = beside.missing.iter().map(Gone::new);
        let (away, missing) = gone.partition(|pool| pool.away);
        let mut list = Self {
            checks: Vec::new(),
            missing,
            away,
            problems: Vec::new(),
            muted: Vec::new(),
            unread: Vec::new(),
            waiting: false,
        };
        // The dashboard says which packages are missing instead.
        if dashboard::not_installed(found) {
            return list;
        }
        list.checks = dashboard::failures(dashboard::checks(found));
        list.problems = dashboard::problems(found, facts, disks_of);
        let topology = reading(&found.status, &found.stale.status).data;
        for (pool, root) in topology.into_iter().flat_map(|t| &t.pools) {
            list.problems.extend(disks(pool, root, disks_of, heat));
            list.unread.extend(unread(pool, root, disks_of, heat));
        }
        if heat.silent {
            let silent =
                "Could not read the SMART values of the disks: the helper does not answer.";
            list.unread.push(silent.into());
        }
        list.waiting = beside.sources.is_none();
        let more = beside.sources.map(|s| problems(found, s, &beside.missing));
        let (more, notes) = more.unwrap_or_default();
        list.problems.extend(more);
        list.unread.extend(notes);
        let now = unix(found.observed_at);
        for problem in std::mem::take(&mut list.problems) {
            match beside.seen.muted(now, &problem.key()) {
                Some(mute) => list.muted.push((problem, mute.clone(), mute.until.into())),
                None => list.problems.push(problem),
            }
        }
        list
    }

    /// Count each entry once, but nothing that somebody muted. What could not be read may hide something, so it warns.
    pub(crate) fn count(&self) -> Count {
        let troubles = self.problems.iter().map(|problem| problem.trouble);
        let troubles = troubles.chain(self.missing.iter().map(|_| Trouble::Missing));
        let severe = troubles.filter(|trouble| trouble.severity() == Severity::Error);
        let errors = severe.count();
        let all = self.checks.len() + self.missing.len() + self.problems.len() + self.unread.len();
        Count {
            errors,
            warnings: all - errors,
        }
    }
}

/// What the sources beside the pools say, and what nobody could read.
fn problems(
    found: &Discovery,
    sources: &Sources,
    missing: &[Missing],
) -> (Vec<Problem>, Vec<String>) {
    let Sources {
        shares,
        schedules,
        module,
    } = sources;
    let mut notes = Vec::new();
    let mut problems = Vec::new();
    // A host without a server has no shares to read.
    if found.servers.any() {
        let errors = shares.errors.iter();
        notes.extend(errors.map(|(what, error)| unreadable(what, *error)));
        problems.extend(shares::problems(
            shares,
            found.datasets.is_ok().then_some(missing),
        ));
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
        trouble: Trouble::Parameters,
        key: format!("parameters:{}", names.join(",")),
        title,
        text: format!(
            "Until then ZFS runs with other values than the saved ones: {}.",
            names.join(", ")
        ),
        href: "/host".into(),
        page: "host",
    })
}

#[cfg(test)]
mod tests {
    use super::{Count, Problem, Trouble};

    #[test]
    fn the_count_names_only_what_there_is() {
        let count = |errors, warnings| Count { errors, warnings };
        for (count, text, class) in [
            (count(0, 0), "", ""),
            (count(0, 1), "1 warning", "warning"),
            (count(1, 0), "1 error", "error"),
            (count(1, 2), "1 error, 2 warnings", "error"),
        ] {
            assert_eq!((count.text().as_str(), count.class()), (text, class));
        }
    }

    #[test]
    fn a_problem_that_becomes_an_error_has_another_key() {
        // The same disk may go from DEGRADED to FAULTED while the pool stays DEGRADED.
        let key = |hurt| {
            let problem = Problem {
                trouble: Trouble::Pool { hurt },
                title: String::new(),
                text: String::new(),
                href: String::new(),
                page: "pool",
                key: "state:1:DEGRADED:2".into(),
            };
            problem.key()
        };
        assert_ne!(key(false), key(true));
    }
}
