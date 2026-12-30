//! The form for the snapshots that a schedule takes and deletes.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::calendar::{Runs, TimeField};
use super::field::Problem;
use super::nav::{Branch, nav};
use super::outcome::Step;
use super::schedules::{Which, which};
use super::{Frame, href, page};
use crate::workflow::schedules::OFF;
use crate::workflow::snapshots::NAME;
use zino_core::change::in_subtree;
use zino_core::discovery::Discovery;
use zino_core::schedule::policy::valid_dataset;
use zino_core::schedule::snapshots::TIMER;
use zino_core::schedule::{Schedule, Schedules, Source, Target, Work};

pub(super) const FORM: &str = "/schedules/snapshots";
const RUNS_AT: &str = "/schedules/snapshots/runs";
/// What a new policy starts with.
pub(crate) const FIRST: &str = "24h 30d 3m";

pub(super) fn link(dataset: &str) -> String {
    href(&format!("{FORM}?dataset="), dataset)
}

pub(crate) fn heading(dataset: &str) -> String {
    match dataset {
        "" => "Snapshots".into(),
        dataset => format!("Snapshots of {dataset}"),
    }
}

/// Whether Zino wrote the policy behind a schedule.
pub(super) fn own(schedule: &Schedule) -> bool {
    matches!(&schedule.source, Source::Timer(name) if name == TIMER)
}

/// Why a dataset cannot get a policy, if so.
pub(super) fn refusal(dataset: &str, all: &Schedules) -> Option<String> {
    let above = all.schedules.iter().filter(|schedule| own(schedule));
    let mut above = above.filter_map(|schedule| match &schedule.target {
        Target::Dataset { name, .. } if name != dataset && schedule.covers(dataset) => Some(name),
        _ => None,
    });
    match above.next() {
        Some(name) => Some(format!("The policy of {name} covers it.")),
        None => (!valid_dataset(dataset)).then(|| NAME.into()),
    }
}

/// Which dataset the policy is for.
pub(crate) fn dataset(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    all: &Schedules,
) -> Response {
    let kind = Which {
        heading: "Snapshots",
        action: FORM,
        work: "",
        field: ("dataset", "Dataset"),
    };
    let names = found.datasets.iter().flat_map(|all| all.keys());
    let names = names.map(|name| (name.as_str(), refusal(name, all)));
    which(found, frame, status, kind, names.collect())
}

/// Schedules of others for the same datasets, which run too.
pub(crate) fn others(all: &Schedules, dataset: &str, recursive: bool) -> Option<String> {
    let meets = |schedule: &&Schedule| {
        let below = |name: &str| recursive && in_subtree(name, dataset);
        let taken = matches!(schedule.work, Work::Snapshots | Work::Pruning) && !own(schedule);
        taken
            && (schedule.covers(dataset)
                || matches!(&schedule.target, Target::Dataset { name, .. } if below(name)))
    };
    let (mut same, mut beside) = (Vec::new(), Vec::new());
    for schedule in all.schedules.iter().filter(meets) {
        match (&schedule.source, &schedule.target) {
            (Source::File(path), Target::Dataset { name, .. }) => {
                same.push(format!("{path} for {name}: {}", schedule.when));
            }
            _ => beside.push(schedule.when.as_str()),
        }
    }
    let mut warnings = Vec::new();
    if !same.is_empty() {
        warnings.push(format!(
            "Another configuration of sanoid covers the same snapshots ({}). Each deletes those of the other, so the shorter retention wins. Zino does not change that file.",
            same.join("; ")
        ));
    }
    if !beside.is_empty() {
        warnings.push(format!(
            "zfs-auto-snapshot takes snapshots here too ({}). Both run, and neither deletes those of the other.",
            beside.join(", ")
        ));
    }
    (!warnings.is_empty()).then(|| warnings.join(" "))
}

#[derive(Template)]
#[template(path = "snapshot-schedule.html")]
struct Page<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    heading: String,
    step: Option<Step>,
    dataset: &'a str,
    back: String,
    keep: TimeField,
    recursive: bool,
    /// Whether there is something that a new policy can be for.
    there: bool,
    warning: Option<String>,
    problem: Option<Problem>,
}

/// Everything about the form of a dataset.
pub(crate) struct Form<'a> {
    pub(crate) dataset: &'a str,
    pub(crate) there: bool,
    /// Whether it has a policy that can end.
    pub(crate) on: bool,
    /// What the form holds, and what it means.
    pub(crate) keep: String,
    pub(crate) recursive: bool,
    pub(crate) runs: Option<Runs>,
    pub(crate) warning: Option<String>,
}

pub(crate) fn form(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    form: Form<'_>,
    problem: Option<Problem>,
) -> Response {
    let mut presets = vec![
        (FIRST, "A day by hour, a month by day, three months"),
        ("48h 14d", "Two days by hour, two weeks by day"),
        ("14d 8w 12m", "Two weeks by day, two months by week, a year"),
        ("30d", "One a day for a month"),
    ]
    .into_iter()
    .map(|(text, label)| (text, format!("{text}: {label}")))
    .collect::<Vec<_>>();
    if !form.there {
        presets.clear();
    }
    if form.on {
        presets.push((OFF, "Off".into()));
    }
    let page_data = Page {
        nav: nav(found, form.there.then_some(form.dataset), false),
        heading: heading(form.dataset),
        step: Some(Step::Configure),
        back: match form.there {
            true => format!("{}?tab=schedules", href("/datasets/", form.dataset)),
            false => "/schedules".into(),
        },
        dataset: form.dataset,
        keep: TimeField::new(&form.keep, presets, RUNS_AT, form.runs),
        recursive: form.recursive,
        there: form.there,
        warning: form.warning,
        problem,
        frame,
    };
    page(status, &page_data)
}
