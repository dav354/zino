//! What maintains pools and datasets by itself, whoever set it up.

use std::collections::BTreeMap;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::attention::{Problem, Trouble};
use super::calendar::{Runs, TimeField};
use super::dataset::{Action, Tab};
use super::field;
use super::nav::{Branch, nav};
use super::outcome::Step;
use super::{Frame, Moment, href, icon, page, selftests, snapshots, unreadable};
use crate::workflow::schedules::{CRON as CRON_WORD, OFF, text};
use zino_core::discovery::Discovery;
use zino_core::maintenance::valid_pool_name;
use zino_core::schedule::selftest::{PREFIX, TESTS, Test, Whose};
use zino_core::schedule::timer::{
    self, ByCron, Found, INTERVALS, Interval, Job, Own, TimerPlan, Wanted,
};
use zino_core::schedule::{CRON, Schedule, Schedules, Source, State, Target, Work};
use zino_core::task::Facts;

#[derive(Template)]
#[template(path = "schedules-table.html")]
pub(super) struct Table {
    notes: Vec<String>,
    rows: Vec<Row>,
    /// What nobody does here, as far as Zino can see.
    lacking: Option<&'static str>,
}

struct Row {
    work: &'static str,
    target: String,
    /// The page of a pool or dataset that is there.
    href: Option<String>,
    scope: String,
    when: String,
    source: String,
    /// Neither a timer of OpenZFS nor one of Zino.
    external: bool,
    last: Option<Moment>,
    next: Option<Moment>,
    state: String,
    class: &'static str,
    reason: &'static str,
    /// The form that changes it.
    change: Option<String>,
}

/// How a schedule is doing. The class is `bad` or `warn` if something is wrong with it.
pub(crate) struct Verdict {
    pub(crate) word: String,
    pub(crate) class: &'static str,
    /// Why the state is not known, or what is missing.
    pub(crate) reason: &'static str,
}

/// What is wrong with a schedule, if anything, in one place for every page.
pub(crate) fn verdict(schedule: &Schedule) -> Verdict {
    let (word, mut class, mut reason) = match schedule.state {
        State::Running => ("running", "ok", ""),
        State::Succeeded => ("OK", "ok", ""),
        State::Failed => ("failed", "bad", ""),
        State::Paused => ("paused", "warn", "the last run has not finished"),
        State::Cancelled => ("cancelled", "warn", "the last run has not finished"),
        State::FoundErrors => ("", "bad", ""),
        State::Unproven => ("unknown", "muted", "nothing tells how the last run ended"),
        State::Late => ("late", "warn", "the last date passed without a run"),
        State::Overdue => (
            "failed",
            "bad",
            "a snapshot that was due is missing; the journal of zino-snapshots.service says why",
        ),
        State::Replaced => (
            "other dataset",
            "warn",
            "another dataset has this name now, and the policy applies to it",
        ),
        State::Skipped => ("skipped", "warn", "systemd did not start it"),
        State::Waiting => ("not run yet", "muted", ""),
        State::Stopped => ("stopped", "bad", "the timer is enabled but does not run"),
        State::Forgotten => ("unknown", "muted", "the host restarted since the last run"),
        State::NoJournal => ("unknown", "muted", "the journal cannot be read"),
        // Nothing is wrong here, so no word stands before the reason.
        State::NoRecord if schedule.last.is_some() => (
            "",
            "muted",
            "cron keeps no result; the pool records its last run, whoever started it",
        ),
        State::NoRecord => ("", "muted", "cron keeps no result"),
        State::NoProof => ("", "muted", "sanoid does not report a failed snapshot"),
        State::InDiskLog => ("", "muted", "the page of each disk shows its tests"),
        State::FailedInLog => (
            "failed",
            "bad",
            "a disk reports a failed test; its page shows which",
        ),
    };
    if test(schedule).is_some() && schedule.state == State::Failed {
        reason = "a test did not start; the journal names the disk";
    }
    let mut word = match schedule.errors {
        Some(1) => "1 error".into(),
        Some(count) => format!("{count} errors"),
        None => word.to_owned(),
    };
    if schedule.missing {
        reason = match schedule.target {
            Target::Pool(_) => "Pool not imported",
            Target::Disk { there: true, .. } => "No imported pool uses this disk",
            Target::Disk { .. } => "Disk missing",
            _ => "Dataset missing",
        };
        if word.is_empty() {
            word = std::mem::take(&mut reason).into();
        }
        if class == "muted" {
            class = "warn";
        }
    }
    Verdict {
        word,
        class,
        reason,
    }
}

impl Row {
    fn new(schedule: &Schedule, may_change: bool) -> Self {
        let (target, link, scope) = match &schedule.target {
            Target::Pool(name) => (name.clone(), Some(href("/pools/", name)), String::new()),
            Target::Dataset { name, recursive } => {
                let scope = match recursive {
                    Some(true) => "and everything below",
                    Some(false) => "",
                    None => "perhaps with everything below",
                };
                (name.clone(), Some(Tab::Schedules.href(name)), scope.into())
            }
            Target::Datasets { without } if without.is_empty() => {
                ("Every dataset".into(), None, String::new())
            }
            Target::Datasets { without } => {
                let names = without.iter().map(String::as_str).collect::<Vec<_>>();
                let scope = format!("except {}", names.join(", "));
                ("Every dataset".into(), None, scope)
            }
            Target::Disk { name, .. } => (name.clone(), None, String::new()),
            Target::Disks => ("Disks".into(), None, "that the file selects".into()),
        };
        let Verdict {
            word: state,
            class,
            reason,
        } = verdict(schedule);
        let (source, external) = match &schedule.source {
            Source::Timer(name) => {
                let own =
                    timer::of_openzfs(name) || name.starts_with(PREFIX) || snapshots::own(schedule);
                (name.clone(), !own)
            }
            Source::File(path) => ((*path).into(), true),
        };
        Self {
            work: match schedule.work {
                Work::Scrub => "Scrub",
                Work::Trim => "TRIM",
                Work::Snapshots => "Snapshots",
                Work::Pruning => "Delete old snapshots",
                Work::ShortSelfTest => selftests::heading(Test::Short),
                Work::LongSelfTest => selftests::heading(Test::Long),
                Work::SelfTests => "Self-tests",
            },
            href: link.filter(|_| !schedule.missing),
            target,
            scope,
            when: schedule.when.clone(),
            change: may_change.then(|| change(schedule)).flatten(),
            source,
            external,
            last: schedule.last.map(Moment::from),
            next: schedule.next.map(Moment::from),
            state,
            class,
            reason,
        }
    }
}

/// Schedules that did not do their work, with what that means.
pub(super) fn problems(found: &Schedules) -> Vec<Problem> {
    let rows = found.schedules.iter().map(|s| (s, Row::new(s, false)));
    let bad = rows.filter(|(_, row)| matches!(row.class, "bad" | "warn"));
    let problem = |(schedule, row): (&Schedule, Row)| {
        let effect = match schedule.work {
            Work::Scrub if schedule.state == State::FoundErrors => {
                "The pool has damaged data. Restore the files that zpool status -v names."
            }
            Work::Scrub => "Damaged data stays unnoticed.",
            Work::Trim => "SSDs can become slower.",
            Work::Snapshots => "New snapshots may be missing.",
            Work::Pruning => "Old snapshots may keep their space.",
            Work::ShortSelfTest | Work::LongSelfTest | Work::SelfTests => {
                "Failing disks stay unnoticed."
            }
        };
        let reason = match row.reason {
            "" => String::new(),
            reason => format!(" ({reason})"),
        };
        let title = format!("{} of {}: {}{reason}", row.work, row.target, row.state);
        Problem {
            trouble: Trouble::Schedule {
                failed: row.class == "bad",
            },
            key: format!("schedule:{title}"),
            title,
            text: effect.into(),
            href: "/schedules".into(),
            page: "schedules",
        }
    };
    bad.map(problem).collect()
}

impl Table {
    /// `may_change` links each row that has a form to it.
    fn new(
        found: &Schedules,
        shown: impl Fn(&Schedule) -> bool,
        lacking: &'static str,
        may_change: bool,
    ) -> Self {
        let gaps = found.gaps.iter();
        let rows: Vec<_> = found.schedules.iter().filter(|s| shown(s)).collect();
        // With a gap nobody knows whether something is lacking.
        let lacks = found.gaps.is_empty() && !lacking.is_empty();
        Self {
            notes: gaps.map(|gap| unreadable(gap.what, gap.error)).collect(),
            lacking: lacks.then_some(lacking),
            rows: rows.into_iter().map(|s| Row::new(s, may_change)).collect(),
        }
    }

    pub(super) fn of_pool(found: &Schedules, pool: &str, may_change: bool) -> Self {
        let scrub = |s: &Schedule| s.work == Work::Scrub && s.maintains(pool);
        let lacking = match found.schedules.iter().any(scrub) {
            true => "",
            false => "No schedule scrubs this pool.",
        };
        Self::new(
            found,
            |schedule| schedule.maintains(pool),
            lacking,
            may_change,
        )
    }

    pub(super) fn of_dataset(found: &Schedules, dataset: &str, may_change: bool) -> Self {
        let taken = |s: &Schedule| s.work == Work::Snapshots && s.covers(dataset);
        let lacking = match found.schedules.iter().any(taken) {
            true => "",
            false => "No schedule takes snapshots of this dataset.",
        };
        Self::new(
            found,
            |schedule| schedule.covers(dataset),
            lacking,
            may_change,
        )
    }
}

#[derive(Template)]
#[template(path = "schedules.html")]
struct Page<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    /// The kinds of schedule that a pool can have.
    add: Vec<Action>,
    table: Table,
}

fn form(job: Job, pool: &str) -> String {
    format!(
        "{}&work={}",
        href("/schedules/timer?pool=", pool),
        job.name()
    )
}

pub(crate) fn heading(job: Job) -> &'static str {
    match job {
        Job::Scrub => "Scrub schedule",
        Job::Trim => "TRIM schedule",
    }
}

/// Which self-test of Zino a schedule is.
fn test(schedule: &Schedule) -> Option<Test> {
    TESTS.into_iter().find(|test| test.work() == schedule.work)
}

/// The form for a schedule of OpenZFS, of Debian's cron job or of Zino.
fn change(schedule: &Schedule) -> Option<String> {
    if let Some(test) = test(schedule) {
        return match &schedule.target {
            Target::Pool(pool) => Some(selftests::link(test, &Whose::Pool(pool.clone()))),
            Target::Disk { name, .. } => Some(selftests::link(test, &Whose::Former(name.clone()))),
            _ => None,
        };
    }
    if let (true, Target::Dataset { name, .. }) = (snapshots::own(schedule), &schedule.target) {
        return Some(snapshots::link(name));
    }
    let job = Job::of(schedule.work)?;
    let Target::Pool(pool) = &schedule.target else {
        return None;
    };
    let known = match &schedule.source {
        Source::Timer(name) => INTERVALS.iter().any(|i| job.timer(*i, pool) == *name),
        Source::File(path) => *path == CRON,
    };
    (known && valid_pool_name(pool)).then(|| form(job, pool))
}

/// Why a pool cannot have such a schedule, if so.
fn refusal(job: Job, pool: &str, facts: Option<&Facts>) -> Option<&'static str> {
    if !valid_pool_name(pool) {
        return Some("The timers of OpenZFS cannot name a pool with a space.");
    }
    match (job, facts) {
        (Job::Scrub, _) => None,
        (Job::Trim, Some(facts)) if facts.trims => None,
        (Job::Trim, Some(_)) => Some("No disk of this pool supports TRIM."),
        (Job::Trim, None) => Some("Zino could not read whether a disk of this pool supports TRIM."),
    }
}

/// One kind of schedule, with the link to its form or the reason why there is none.
fn kind(id: &'static str, label: &'static str, href: String, reason: Option<&str>) -> Action {
    Action {
        id,
        label,
        icon: icon::CLOCK,
        href,
        fields: Vec::new(),
        reason: reason.map(Into::into),
    }
}

/// The menu of kinds.
fn kinds(
    link: impl Fn(Job) -> String,
    refusal: impl Fn(Job) -> Option<&'static str>,
    self_tests: Option<[Action; 2]>,
) -> Vec<Action> {
    let pool = [
        ("add-scrub", "Scrub", Job::Scrub),
        ("add-trim", "TRIM", Job::Trim),
    ];
    let pool = pool.map(|(id, label, job)| kind(id, label, link(job), refusal(job)));
    pool.into_iter()
        .chain(self_tests.into_iter().flatten())
        .collect()
}

fn self_tests(link: impl Fn(Test) -> String, reason: Option<&str>) -> [Action; 2] {
    TESTS.map(|test| {
        let id = match test {
            Test::Short => "add-short-self-test",
            Test::Long => "add-long-self-test",
        };
        kind(id, selftests::heading(test), link(test), reason)
    })
}

/// What can be scheduled for a pool.
pub(super) fn add(pool: &str, facts: Option<&Facts>, smartctl: bool) -> Vec<Action> {
    let whose = Whose::Pool(pool.into());
    let tests = smartctl.then(|| self_tests(|test| selftests::link(test, &whose), None));
    kinds(
        |job| form(job, pool),
        |job| refusal(job, pool, facts),
        tests,
    )
}

/// What can be scheduled for a dataset.
pub(super) fn add_to_dataset(all: &Schedules, dataset: &str) -> Vec<Action> {
    let reason = snapshots::refusal(dataset, all);
    let add = || add_snapshots(snapshots::link(dataset), reason.as_deref());
    all.sanoid.then(add).into_iter().collect()
}

fn add_snapshots(href: String, reason: Option<&str>) -> Action {
    kind("add-snapshots", "Snapshots", href, reason)
}

/// What can be scheduled for some pool or dataset, which the form asks for.
fn add_anywhere(
    found: &Discovery,
    facts: &BTreeMap<String, Facts>,
    all: &Schedules,
) -> Vec<Action> {
    let empty = names(found).next().is_none();
    let empty = empty.then_some("Zino sees no imported pool.");
    let none = |job| {
        let mut refusals = names(found).map(|pool| refusal(job, pool, facts.get(pool)));
        match (refusals.any(|refusal| refusal.is_none()), job) {
            (true, _) => None,
            _ if empty.is_some() => empty,
            (false, Job::Scrub) => Some(
                "The timers of OpenZFS cannot name a pool with a space, and there is no other.",
            ),
            (false, Job::Trim) => Some("Zino sees no pool with a disk that supports TRIM."),
        }
    };
    let link = |job: Job| format!("/schedules/timer?work={}", job.name());
    let test = |test: Test| format!("{}?work={}", selftests::FORM, test.name());
    let mut kinds = kinds(link, none, all.smartctl.then(|| self_tests(test, empty)));
    if all.sanoid {
        let none = found.datasets.as_ref().is_ok_and(BTreeMap::is_empty);
        let none = none.then_some("Zino sees no dataset.");
        kinds.push(add_snapshots(snapshots::FORM.into(), none));
    }
    kinds
}

pub(super) fn names(found: &Discovery) -> impl Iterator<Item = &str> {
    found.pools.iter().flatten().map(|pool| pool.name.as_str())
}

/// Where the form asks for the runs of what is typed.
const RUNS_AT: &str = "/schedules/timer/runs";

pub(crate) const MONTHLY: &str = "*-*-01 02:30";

/// Texts that fill the field, their labels and the full form that systemd gives them.
fn presets(job: Job) -> [(&'static str, &'static str, &'static str); 3] {
    let (cron, full) = match job {
        Job::Scrub => ("Sun *-*-08..14 00:24", "Sun *-*-08..14 00:24:00"),
        Job::Trim => ("Sun *-*-01..07 00:24", "Sun *-*-01..07 00:24:00"),
    };
    [
        ("Sat 03:00", "Weekly", "Sat *-*-* 03:00:00"),
        (MONTHLY, "Monthly", "*-*-01 02:30:00"),
        (cron, "Like Debian's cron job", full),
    ]
}

/// The shortest text for what a pool has now.
fn short(job: Job, wanted: &Wanted) -> String {
    let full = text(wanted);
    let packaged = INTERVALS.into_iter().find(|i| i.calendar() == full);
    let preset = presets(job).into_iter().find(|(.., of)| *of == full);
    let short = packaged
        .map(Interval::name)
        .or(preset.map(|(text, ..)| text));
    short.unwrap_or(full).into()
}

/// What a change does, e.g. `from off to Sat 03:00`.
pub(crate) fn way(plan: &TimerPlan) -> String {
    let name = |wanted: &Wanted| match wanted {
        Wanted::Cron => "Debian's cron job".into(),
        wanted => short(plan.job, wanted),
    };
    let before = plan.found.current(plan.job);
    let before = before.map_or("an unclear state".into(), |wanted| name(&wanted));
    format!("from {before} to {}", name(&plan.wanted))
}

pub(crate) struct TimerForm {
    job: Job,
    pool: String,
    work: &'static str,
    time: TimeField,
    /// What the field takes beside a time.
    words: String,
    pub(crate) notes: Vec<String>,
    problem: Option<field::Problem>,
}

impl TimerForm {
    /// `typed` was submitted before; else the form has what the pool has now, with its `runs`.
    pub(crate) fn new(
        job: Job,
        pool: &str,
        found: &Found,
        typed: Option<&str>,
        runs: Option<Runs>,
        problem: Option<field::Problem>,
    ) -> Self {
        let current = found.current(job);
        let by_cron = found.by_cron(job);
        let now = || current.as_ref().map(|wanted| short(job, wanted));
        let value = typed.map(str::to_owned).or_else(now).unwrap_or_default();
        let mut offered = Vec::new();
        let mut words = "Zino's own words: `off` runs nothing".to_owned();
        if found.guid.is_some() {
            offered.extend(presets(job).map(|(text, label, _)| (text, label.to_owned())));
            words += ", `weekly` and `monthly` are the dates of OpenZFS";
        }
        let there = found.can_return(job) || current == Some(Wanted::Cron);
        if let (Some(when), true) = (&found.cron, there) {
            offered.push((CRON_WORD, format!("Debian's cron job itself, {when}")));
            words += ", `cron` leaves the pool to Debian's cron job";
        }
        offered.push((OFF, "Off".into()));
        words.push('.');
        let alone = current.is_none() && found.weekly.off() && found.monthly.off();
        let hint = match (alone, by_cron, found.cron_runs) {
            (_, ByCron::Yes | ByCron::OnlyNvme, false) => {
                "Cron does not run now. Once it does, Debian's job works on this pool too, unless a time or `off` takes the pool out of it."
            }
            (true, ByCron::OnlyNvme, true) => {
                "Debian's cron job trims this pool only if every disk is NVMe. `cron` makes it trim the pool in any case."
            }
            _ if current.is_none() => {
                "More than one schedule is on, or a timer is half on. Any entry here cleans this up."
            }
            _ => "",
        };
        let own = job.own_file(pool);
        let mut notes: Vec<_> = Some(hint.to_owned())
            .filter(|h| !h.is_empty())
            .into_iter()
            .collect();
        if found.own == Own::Foreign {
            notes.push(format!(
                "{own} was changed by hand. Zino leaves it as it is, so only `off` and times that need no file are possible."
            ));
        }
        for interval in INTERVALS {
            let others = found.others(interval, &own);
            if !others.is_empty() {
                let when = &found.timer(interval).when;
                let files = others.join(" and ");
                notes.push(format!(
                    "The {} timer runs at {when}. {files} changes it.",
                    interval.name()
                ));
            }
        }
        Self {
            job,
            pool: pool.into(),
            work: job.name(),
            time: TimeField::new(&value, offered, RUNS_AT, runs),
            words,
            notes,
            problem,
        }
    }
}

#[derive(Template)]
#[template(path = "timer-form.html")]
struct TimerPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    heading: &'static str,
    step: Option<Step>,
    pool_href: String,
    form: TimerForm,
}

pub(crate) fn timer(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    form: TimerForm,
) -> Response {
    let page_data = TimerPage {
        nav: nav(found, Some(&form.pool), false),
        heading: heading(form.job),
        step: Some(Step::Configure),
        pool_href: href("/pools/", &form.pool),
        form,
        frame,
    };
    page(status, &page_data)
}

#[derive(Template)]
#[template(path = "timer-pool.html")]
struct PoolPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    step: Option<Step>,
    kind: Which,
    /// Each with the reason why it cannot be chosen.
    names: Vec<Choosable<'a>>,
}

type Choosable<'a> = (&'a str, Option<String>);

pub(super) const POOL: (&str, &str) = ("pool", "Pool");

/// The kind of schedule that needs a pool or a dataset.
pub(super) struct Which {
    pub(super) heading: &'static str,
    pub(super) action: &'static str,
    /// Empty if the address says it.
    pub(super) work: &'static str,
    /// What is chosen, in the request and as the label.
    pub(super) field: (&'static str, &'static str),
}

/// Which pool the schedule is for. Its form follows, since what it offers depends on the pool.
pub(crate) fn pool(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    job: Job,
    facts: &BTreeMap<String, Facts>,
) -> Response {
    let kind = Which {
        heading: heading(job),
        action: "/schedules/timer",
        work: job.name(),
        field: POOL,
    };
    let pools = names(found).map(|name| {
        let reason = refusal(job, name, facts.get(name));
        (name, reason.map(str::to_owned))
    });
    which(found, frame, status, kind, pools.collect())
}

pub(super) fn which(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    kind: Which,
    names: Vec<Choosable<'_>>,
) -> Response {
    let page_data = PoolPage {
        nav: nav(found, None, false),
        step: Some(Step::Configure),
        kind,
        names,
        frame,
    };
    page(status, &page_data)
}

/// `may_change` adds the menu and the links to the forms.
pub(crate) fn schedules(
    found: &Discovery,
    frame: Frame<'_>,
    all: &Schedules,
    facts: &BTreeMap<String, Facts>,
    may_change: bool,
) -> Response {
    let lacking = match all.schedules.is_empty() {
        true => "Nothing is scheduled.",
        false => "",
    };
    let page_data = Page {
        nav: nav(found, None, false),
        add: match may_change {
            true => add_anywhere(found, facts, all),
            false => Vec::new(),
        },
        table: Table::new(all, |_| true, lacking, may_change),
        frame,
    };
    page(StatusCode::OK, &page_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scrub(state: State, errors: Option<u64>) -> Schedule {
        Schedule {
            work: Work::Scrub,
            target: Target::Pool("tank".into()),
            when: "monthly".into(),
            source: Source::File(CRON),
            last: None,
            next: None,
            state,
            errors,
            missing: false,
        }
    }

    #[test]
    fn a_snapshot_schedule_links_to_its_target_only_while_it_exists() {
        let mut schedule = Schedule {
            work: Work::Snapshots,
            target: Target::Dataset {
                name: "tank/my files".into(),
                recursive: Some(true),
            },
            ..scrub(State::NoRecord, None)
        };
        assert_eq!(
            Row::new(&schedule, false).href.as_deref(),
            Some("/datasets/tank/my%20files?tab=schedules")
        );
        schedule.missing = true;
        assert!(Row::new(&schedule, false).href.is_none());
    }

    #[test]
    fn a_scrub_with_errors_does_not_call_the_damage_unnoticed() {
        let schedules = vec![
            scrub(State::FoundErrors, Some(3)),
            scrub(State::Paused, None),
            scrub(State::Succeeded, None),
        ];
        let found = Schedules {
            schedules,
            ..Schedules::default()
        };
        let [damaged, paused] = &problems(&found)[..] else {
            panic!("two of them need attention");
        };
        assert!(damaged.title.ends_with("tank: 3 errors"), "{damaged:?}");
        assert!(damaged.text.contains("has damaged data"), "{damaged:?}");
        assert!(paused.title.contains("paused"), "{paused:?}");
        assert!(paused.text.contains("unnoticed"), "{paused:?}");
    }

    #[test]
    fn a_pool_that_no_timer_can_name_has_no_form() {
        let facts = Facts {
            trims: true,
            ..Facts::default()
        };
        for (pool, refused) in [("my pool", true), ("tank", false)] {
            for action in add(pool, Some(&facts), false) {
                assert_eq!(action.reason.is_some(), refused, "{pool} {}", action.id);
            }
            // Debian's cron job works on both.
            let schedule = Schedule {
                target: Target::Pool(pool.into()),
                ..scrub(State::NoRecord, None)
            };
            assert_eq!(change(&schedule).is_none(), refused, "{pool}");
        }
    }
}
