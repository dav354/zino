//! What maintains pools and datasets by itself, whoever set it up.

use std::collections::BTreeMap;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::attention::Problem;
use super::dataset::Action;
use super::field::{self, Choice};
use super::nav::{Branch, nav};
use super::outcome::Step;
use super::{Frame, Moment, href, icon, page, unreadable};
use zino_core::discovery::Discovery;
use zino_core::schedule::timer::{ByCron, Found, INTERVALS, Interval, Job, Load, Timer, Wanted};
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
    state: &'static str,
    class: &'static str,
    /// Why the state is not known, or what is missing.
    reason: &'static str,
    /// The form that changes it.
    change: Option<String>,
}

fn state(state: State) -> (&'static str, &'static str, &'static str) {
    match state {
        State::Running => ("running", "ok", ""),
        State::Succeeded => ("OK", "ok", ""),
        State::Failed => ("failed", "bad", ""),
        State::Late => ("late", "warn", "the last date passed without a run"),
        State::Skipped => ("skipped", "warn", "systemd did not start it"),
        State::Waiting => ("not run yet", "muted", ""),
        State::Stopped => ("stopped", "bad", "the timer is enabled but does not run"),
        State::Forgotten => ("unknown", "muted", "the host restarted since the last run"),
        State::NoJournal => ("unknown", "muted", "the journal cannot be read"),
        // Nothing is wrong here, so no word stands before the reason.
        State::NoRecord => ("", "muted", "cron keeps no result"),
        State::NoProof => ("", "muted", "sanoid does not report a failed snapshot"),
        State::InDiskLog => ("", "muted", "the page of each disk shows its tests"),
    }
}

/// The templates that OpenZFS installs.
fn of_openzfs(timer: &str) -> bool {
    let templates = ["zfs-scrub-weekly@", "zfs-scrub-monthly@"].into_iter();
    let mut templates = templates.chain(["zfs-trim-weekly@", "zfs-trim-monthly@"]);
    templates.any(|template| timer.starts_with(template))
}

impl Row {
    fn new(schedule: &Schedule, may_change: bool) -> Self {
        let (target, page, scope) = match &schedule.target {
            Target::Pool(name) => (name.clone(), Some("/pools/"), String::new()),
            Target::Dataset { name, recursive } => {
                let scope = match recursive {
                    Some(true) => "and everything below",
                    Some(false) => "",
                    None => "perhaps with everything below",
                };
                (name.clone(), Some("/datasets/"), scope.into())
            }
            Target::Datasets { without } if without.is_empty() => {
                ("Every dataset".into(), None, String::new())
            }
            Target::Datasets { without } => {
                let names = without.iter().map(String::as_str).collect::<Vec<_>>();
                let scope = format!("except {}", names.join(", "));
                ("Every dataset".into(), None, scope)
            }
            Target::Disks => ("Disks".into(), None, "that the file selects".into()),
        };
        let (mut state, mut class, mut reason) = state(schedule.state);
        if schedule.state == State::NoRecord && schedule.last.is_some() {
            reason = "cron keeps no result; the pool records its last run, whoever started it";
        }
        if schedule.missing {
            reason = match schedule.target {
                Target::Pool(_) => "Pool not imported",
                _ => "Dataset missing",
            };
            if state.is_empty() {
                (state, reason) = (reason, "");
            }
            if class == "muted" {
                class = "warn";
            }
        }
        let (source, external) = match &schedule.source {
            Source::Timer(name) => (name.clone(), !of_openzfs(name)),
            Source::File(path) => ((*path).into(), true),
        };
        Self {
            work: match schedule.work {
                Work::Scrub => "Scrub",
                Work::Trim => "TRIM",
                Work::Snapshots => "Snapshots",
                Work::Pruning => "Delete old snapshots",
                Work::SelfTests => "Self-tests",
            },
            href: page
                .filter(|_| !schedule.missing)
                .map(|page| href(page, &target)),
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
            Work::Scrub => "Damaged data stays unnoticed.",
            Work::Trim => "SSDs can become slower.",
            Work::Snapshots => "New snapshots may be missing.",
            Work::Pruning => "Old snapshots may keep their space.",
            Work::SelfTests => "Failing disks stay unnoticed.",
        };
        let reason = match row.reason {
            "" => String::new(),
            reason => format!(" ({reason})"),
        };
        Problem {
            title: format!("{} of {}: {}{reason}", row.work, row.target, row.state),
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

    pub(super) fn of_dataset(found: &Schedules, dataset: &str) -> Self {
        let taken = |s: &Schedule| s.work == Work::Snapshots && s.covers(dataset);
        let lacking = match found.schedules.iter().any(taken) {
            true => "",
            false => "No schedule takes snapshots of this dataset.",
        };
        Self::new(found, |schedule| schedule.covers(dataset), lacking, false)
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
        work(job)
    )
}

pub(crate) fn heading(job: Job) -> &'static str {
    match job {
        Job::Scrub => "Scrub schedule",
        Job::Trim => "TRIM schedule",
    }
}

fn work(job: Job) -> &'static str {
    match job {
        Job::Scrub => "scrub",
        Job::Trim => "trim",
    }
}

/// The form for a schedule of OpenZFS or of Debian's cron job.
fn change(schedule: &Schedule) -> Option<String> {
    let job = match schedule.work {
        Work::Scrub => Job::Scrub,
        Work::Trim => Job::Trim,
        _ => return None,
    };
    let Target::Pool(pool) = &schedule.target else {
        return None;
    };
    let known = match &schedule.source {
        Source::Timer(name) => INTERVALS.iter().any(|i| job.timer(*i, pool) == *name),
        Source::File(path) => *path == CRON,
    };
    known.then(|| form(job, pool))
}

/// Why a pool cannot be trimmed, if so.
fn no_trim(facts: Option<&Facts>) -> Option<&'static str> {
    match facts {
        Some(facts) if facts.trims => None,
        Some(_) => Some("No disk of this pool supports TRIM."),
        None => Some("Zino could not read whether a disk of this pool supports TRIM."),
    }
}

/// The menu of kinds, each with the link to its form or the reason why there is none.
fn kinds(link: impl Fn(Job) -> String, scrub: Option<&str>, trim: Option<&str>) -> Vec<Action> {
    let action = |id, label, job, reason: Option<&str>| Action {
        id,
        label,
        icon: icon::CLOCK,
        href: link(job),
        fields: Vec::new(),
        reason: reason.map(Into::into),
    };
    vec![
        action("add-scrub", "Scrub", Job::Scrub, scrub),
        action("add-trim", "TRIM", Job::Trim, trim),
    ]
}

/// What can be scheduled for a pool.
pub(super) fn add(pool: &str, facts: Option<&Facts>) -> Vec<Action> {
    kinds(|job| form(job, pool), None, no_trim(facts))
}

/// What can be scheduled for some pool, which the form asks for.
fn add_anywhere(found: &Discovery, facts: &BTreeMap<String, Facts>) -> Vec<Action> {
    let none = names(found).next().is_none();
    let none = none.then_some("Zino sees no imported pool.");
    let trims = names(found).any(|pool| no_trim(facts.get(pool)).is_none());
    let trim = (!trims).then_some("Zino sees no pool with a disk that supports TRIM.");
    let link = |job| format!("/schedules/timer?work={}", work(job));
    kinds(link, none, none.or(trim))
}

fn names(found: &Discovery) -> impl Iterator<Item = &str> {
    found.pools.iter().flatten().map(|pool| pool.name.as_str())
}

/// When a timer runs: with its delay of up to an hour as packaged, else as the host has set it.
pub(crate) fn date(timer: &Timer, interval: Interval) -> String {
    match (timer.packaged(interval), interval) {
        (true, Interval::Weekly) => "every Monday between 00:00 and 01:00".into(),
        (true, Interval::Monthly) => "on the first of every month between 00:00 and 01:00".into(),
        (false, _) => changed(timer),
    }
}

/// The calendar that counts instead of the packaged one, and where it comes from.
fn changed(timer: &Timer) -> String {
    let when = match timer.when.as_str() {
        "" => "without a date",
        when => when,
    };
    match timer.files.is_empty() {
        true => when.into(),
        false => format!("{when}, as {} sets it", timer.files.join(" and ")),
    }
}

pub(crate) struct TimerForm {
    job: Job,
    pool: String,
    work: &'static str,
    choices: Vec<Choice>,
    hint: &'static str,
    problem: Option<field::Problem>,
}

impl TimerForm {
    pub(crate) fn new(
        job: Job,
        pool: &str,
        found: &Found,
        chosen: Option<Wanted>,
        problem: Option<field::Problem>,
    ) -> Self {
        let current = found.current(job);
        let by_cron = found.by_cron(job);
        let selected = chosen.or(current).unwrap_or(Wanted::Off);
        let mut choices = Vec::new();
        let mut add = |value: &str, label: String, wanted| {
            let label = match current == Some(wanted) {
                true => format!("{label}, as now"),
                false => label,
            };
            choices.push(Choice {
                value: value.into(),
                label,
                selected: selected == wanted,
            });
        };
        if found.guid.is_some() {
            for (interval, usual) in [
                (Interval::Weekly, "Weekly, on Monday"),
                (Interval::Monthly, "Monthly, on the first"),
            ] {
                let timer = found.timer(interval);
                let label = match timer.packaged(interval) || timer.load != Load::Loaded {
                    true => usual.into(),
                    false => format!("The {} timer: {}", interval.name(), changed(timer)),
                };
                add(interval.name(), label, Wanted::Every(interval));
            }
        }
        let there = found.can_return(job) || current == Some(Wanted::Cron);
        if let (Some(when), true) = (&found.cron, there) {
            add("cron", format!("Debian's cron job, {when}"), Wanted::Cron);
        }
        add("off", "Off".into(), Wanted::Off);
        let alone = current.is_none() && found.weekly.off() && found.monthly.off();
        let hint = match (alone, by_cron, found.cron_runs) {
            (_, ByCron::Yes | ByCron::OnlyNvme, false) => {
                "Cron does not run now. Once it does, Debian's job works on this pool too, unless a choice here takes the pool out of it."
            }
            (true, ByCron::OnlyNvme, true) => {
                "Debian's cron job trims this pool only if every disk is NVMe. The choice of cron makes it trim the pool in any case."
            }
            _ if current.is_none() => {
                "More than one schedule is on, or a timer is half on. Any choice cleans this up."
            }
            _ => "",
        };
        Self {
            job,
            pool: pool.into(),
            work: work(job),
            choices,
            hint,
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
    heading: &'static str,
    step: Option<Step>,
    work: &'static str,
    /// Each with the reason why it cannot be chosen.
    pools: Vec<(&'a str, Option<&'static str>)>,
}

/// Which pool the schedule is for. Its form follows, since what it offers depends on the pool.
pub(crate) fn pool(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    job: Job,
    facts: &BTreeMap<String, Facts>,
) -> Response {
    let choice = |name| match (job, facts.get(name)) {
        (Job::Trim, Some(facts)) if !facts.trims => (name, Some("no disk supports TRIM")),
        (Job::Trim, None) => (name, Some("TRIM support unknown")),
        _ => (name, None),
    };
    let page_data = PoolPage {
        nav: nav(found, None, false),
        heading: heading(job),
        step: Some(Step::Configure),
        work: work(job),
        pools: names(found).map(choice).collect(),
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
            true => add_anywhere(found, facts),
            false => Vec::new(),
        },
        table: Table::new(all, |_| true, lacking, may_change),
        frame,
    };
    page(StatusCode::OK, &page_data)
}
