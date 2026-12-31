//! The form for one of the self-tests of disks.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::calendar::{Runs, TimeField};
use super::field::Problem;
use super::nav::{Branch, nav};
use super::outcome::Step;
use super::schedules::{POOL, Which, names, which};
use super::{Frame, href, page};
use crate::workflow::schedules::OFF;
use zino_core::discovery::Discovery;
use zino_core::schedule::selftest::{Disk, State, Test, Whose, own_file};
use zino_core::schedule::timer::Own;
use zino_core::schedule::{Schedules, Source, Target, Work};

pub(super) const FORM: &str = "/schedules/self-tests";

pub(crate) fn heading(test: Test) -> &'static str {
    match test {
        Test::Short => "Short self-test",
        Test::Long => "Long self-test",
    }
}

pub(super) fn link(test: Test, whose: &Whose) -> String {
    let (field, name) = match whose {
        Whose::Pool(pool) => ("pool", pool),
        Whose::Former(disk) => ("disk", disk),
    };
    let form = format!("{FORM}?{field}=");
    format!("{}&work={}", href(&form, name), test.name())
}

/// Which pool the test is for.
pub(crate) fn pool(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    test: Test,
) -> Response {
    let kind = Which {
        heading: heading(test),
        action: FORM,
        work: test.name(),
        field: POOL,
    };
    let pools = names(found).map(|name| (name, None));
    which(found, frame, status, kind, pools.collect())
}

/// A second schedule for the same disks, which runs too.
pub(crate) fn smartd(all: &Schedules) -> Option<String> {
    let mut plans = all
        .schedules
        .iter()
        .filter(|schedule| schedule.work == Work::SelfTests && schedule.target == Target::Disks);
    let plan = plans.next()?;
    let Source::File(path) = &plan.source else {
        return None;
    };
    let when: Vec<_> = std::iter::once(plan)
        .chain(plans)
        .map(|plan| plan.when.as_str())
        .collect();
    Some(format!(
        "smartd already plans self-tests: {}. If its {path} selects the same disks, both schedules run. Zino does not change that file.",
        when.join("; ")
    ))
}

/// Where the form asks for the runs of what is typed.
const RUNS_AT: &str = "/schedules/self-tests/runs";

/// Texts that fill the field, their labels and the full form that systemd gives them. The first
/// one needs no file with a time.
fn presets(test: Test) -> [(&'static str, &'static str, &'static str); 2] {
    match test {
        Test::Short => [
            (
                "Mon *-*-01..14,18..31 00:00",
                "Weekly, not from the 15th to the 17th",
                test.date(),
            ),
            ("*-*-08 00:00", "Monthly", "*-*-08 00:00:00"),
        ],
        Test::Long => [
            ("*-*-15 00:00", "Monthly", test.date()),
            (
                "*-01,04,07,10-15 00:00",
                "Every three months",
                "*-01,04,07,10-15 00:00:00",
            ),
        ],
    }
}

/// What the form has at first: the time of the first disk that is on, or that of Zino.
pub(crate) fn text(whose: &Whose, state: &State) -> String {
    let Whose::Pool(pool) = whose else {
        return OFF.into();
    };
    let mut disks = state.pools.get(pool).into_iter().flatten();
    let now = disks.find(|disk| disk.on());
    let full = now.map_or(state.test.date(), |disk| &disk.timer.when);
    let preset = presets(state.test).into_iter().find(|(.., of)| *of == full);
    preset.map_or(full, |(text, ..)| text).into()
}

#[derive(Template)]
#[template(path = "selftest-form.html")]
struct Page<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    heading: &'static str,
    work: &'static str,
    step: Option<Step>,
    /// The pool, or a disk that is in none.
    name: &'a str,
    /// What `name` is in the request.
    field: &'static str,
    /// Empty for a disk.
    pool_href: String,
    /// Why the disk is in no pool.
    gone: &'static str,
    back: String,
    /// None for a disk, whose test can only go off.
    time: Option<TimeField>,
    disks: Vec<(String, String)>,
    smartd: Option<String>,
    notes: Vec<String>,
    problem: Option<Problem>,
}

fn now(disk: &Disk) -> String {
    match (disk.on(), disk.off(), disk.failed) {
        (true, _, false) => format!("on: {}", disk.when()),
        (true, _, true) => format!("on: {}; a test did not start", disk.when()),
        (_, true, true) => "off, but a failed run is left".into(),
        _ if disk.clean() => "off".into(),
        (_, true, _) => "off, but a time is left".into(),
        _ => "only partly on".into(),
    }
}

/// Files of someone else that change the timer.
fn others(test: Test, disk: &Disk) -> Vec<String> {
    let (id, timer) = (test.unit(&disk.name, "timer"), &disk.timer);
    let foreign = (timer.own == Own::Foreign).then(|| {
        format!(
            "{} was changed by hand. Zino leaves it as it is, so only `off` and the time that the timer has now are possible.",
            own_file(&id)
        )
    });
    let files = (!timer.files.is_empty()).then(|| {
        let files = timer.files.join(" and ");
        format!("{id} runs at {}. {files} changes it.", timer.when)
    });
    foreign.into_iter().chain(files).collect()
}

/// Everything about the form of `whose`.
pub(crate) struct Form<'a> {
    pub(crate) whose: &'a Whose,
    pub(crate) state: &'a State,
    pub(crate) smartd: Option<String>,
    /// What stands in the field, and the runs that it means.
    pub(crate) text: String,
    pub(crate) runs: Option<Runs>,
}

pub(crate) fn form(
    found: &Discovery,
    frame: Frame<'_>,
    status: StatusCode,
    form: Form<'_>,
    problem: Option<Problem>,
) -> Response {
    let state = form.state;
    let (name, disks, gone) = match form.whose {
        Whose::Pool(pool) => (pool, state.pools.get(pool).map(Vec::as_slice), ""),
        Whose::Former(name) => {
            let former = state.former.iter().find(|(disk, _)| disk.name == *name);
            let gone = match former {
                Some((_, true)) => "No imported pool uses it",
                _ => "Disk missing",
            };
            (name, None, gone)
        }
    };
    let pool = matches!(form.whose, Whose::Pool(_));
    let disks = disks.unwrap_or_default();
    let time = pool.then(|| {
        let presets = presets(state.test).map(|(text, label, _)| (text, label.to_owned()));
        let presets = presets.into_iter().chain([(OFF, "Off".to_owned())]);
        TimeField::new(&form.text, presets.collect(), RUNS_AT, form.runs)
    });
    let pool_href = match pool {
        true => href("/pools/", name),
        false => String::new(),
    };
    let nameless = state.nameless.get(name).map_or(0, Vec::len);
    let mut rows: Vec<_> = disks
        .iter()
        .map(|disk| (disk.name.clone(), now(disk)))
        .collect();
    if nameless > 0 {
        let disks = format!("{nameless} without a usable name in /dev/disk/by-id");
        rows.push((disks, "not possible".into()));
    }
    // A helper that was killed left them.
    let left_over = state
        .left_over()
        .then(|| "No timer uses the unit files of this test any more. `off` removes them.".into());
    let page_data = Page {
        nav: nav(found, pool.then_some(name.as_str()), false),
        heading: heading(state.test),
        work: state.test.name(),
        step: Some(Step::Configure),
        field: if pool { "pool" } else { "disk" },
        back: match pool {
            true => pool_href.clone(),
            false => "/schedules".into(),
        },
        pool_href,
        gone,
        name,
        time,
        disks: rows,
        smartd: form.smartd,
        notes: disks
            .iter()
            .flat_map(|disk| others(state.test, disk))
            .chain(left_over)
            .collect(),
        problem,
        frame,
    };
    page(status, &page_data)
}
