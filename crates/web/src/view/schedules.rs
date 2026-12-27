//! What maintains pools and datasets by itself, whoever set it up.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::nav::{Branch, nav};
use super::{Frame, Moment, href, page, unreadable};
use zino_core::discovery::Discovery;
use zino_core::schedule::{Schedule, Schedules, Source, State, Target, Work};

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
    fn new(schedule: &Schedule) -> Self {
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

impl Table {
    fn new(found: &Schedules, shown: impl Fn(&Schedule) -> bool, lacking: &'static str) -> Self {
        let gaps = found.gaps.iter();
        let rows: Vec<_> = found.schedules.iter().filter(|s| shown(s)).collect();
        // With a gap nobody knows whether something is lacking.
        let lacks = found.gaps.is_empty() && !lacking.is_empty();
        Self {
            notes: gaps.map(|gap| unreadable(gap.what, gap.error)).collect(),
            lacking: lacks.then_some(lacking),
            rows: rows.into_iter().map(Row::new).collect(),
        }
    }

    pub(super) fn of_pool(found: &Schedules, pool: &str) -> Self {
        let scrub = |s: &Schedule| s.work == Work::Scrub && s.maintains(pool);
        let lacking = match found.schedules.iter().any(scrub) {
            true => "",
            false => "No schedule scrubs this pool.",
        };
        Self::new(found, |schedule| schedule.maintains(pool), lacking)
    }

    pub(super) fn of_dataset(found: &Schedules, dataset: &str) -> Self {
        let taken = |s: &Schedule| s.work == Work::Snapshots && s.covers(dataset);
        let lacking = match found.schedules.iter().any(taken) {
            true => "",
            false => "No schedule takes snapshots of this dataset.",
        };
        Self::new(found, |schedule| schedule.covers(dataset), lacking)
    }
}

#[derive(Template)]
#[template(path = "schedules.html")]
struct Page<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    table: Table,
}

pub(crate) fn schedules(found: &Discovery, frame: Frame<'_>, all: &Schedules) -> Response {
    let lacking = match all.schedules.is_empty() {
        true => "Nothing is scheduled.",
        false => "",
    };
    let page_data = Page {
        nav: nav(found, None, false),
        table: Table::new(all, |_| true, lacking),
        frame,
    };
    page(StatusCode::OK, &page_data)
}
