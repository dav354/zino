//! The page of one disk: a verdict, its SMART data, ZFS errors and activity.

use std::fmt::Write;

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::icon::DiskIcon;
use super::nav::{Branch, health, nav};
use super::pool::{Disks, device, known, look, names};
use super::{Crumb, Frame, Moment, href, missing, notice, page, reading};
use zino_core::discovery::{Discovery, Vdev};
use zino_core::format::{iec, plural, rfc3339};
use zino_core::seen::Seen;
use zino_core::smart::{Attribute, History, Report, Smart};
use zino_system::metrics::Media;

struct Fact {
    label: &'static str,
    value: String,
    hint: String,
    class: &'static str,
}

struct Test {
    kind: String,
    ago: String,
    result: String,
    class: &'static str,
}

#[derive(Template)]
#[template(path = "disk.html")]
struct DiskPage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    icon: DiskIcon,
    name: String,
    /// The name in ZFS, if it is another one.
    full_name: Option<&'a str>,
    state: &'a str,
    class: &'static str,
    about: String,
    /// When the disk said this, if it does not answer now.
    remembered: Option<Moment>,
    /// Whether nobody knows its serial number.
    nameless: bool,
    path: Option<&'a str>,
    verdict: Option<&'static str>,
    findings: Vec<String>,
    /// Its name in the kernel, for the charts.
    drive: Option<String>,
    record: Option<Record>,
    smart_note: Option<String>,
    facts: Vec<Fact>,
    tests: Vec<Test>,
    attributes: Vec<Attribute>,
    errors: Vec<Fact>,
}

/// The temperatures that a disk recorded, for the script that draws them.
struct Record {
    minutes: u64,
    /// In °C with `-` for a gap, the oldest first.
    values: String,
    /// The end of the record.
    end: String,
    summary: String,
}

impl Record {
    fn new(history: &History, end: String) -> Option<Self> {
        let known = history.celsius.iter().flatten();
        let (low, high) = (known.clone().min()?, known.max()?);
        let mut values = String::new();
        for value in &history.celsius {
            let _ = match value {
                Some(celsius) => write!(values, " {celsius}"),
                None => write!(values, " -"),
            };
        }
        let hours = history.minutes * history.celsius.len() as u64 / 60;
        let span = match hours {
            0..48 => plural(hours.max(1), "hour"),
            _ => plural(hours / 24, "day"),
        };
        Some(Self {
            minutes: history.minutes,
            values: values.trim_start().into(),
            end,
            summary: format!("{low} to {high} °C in {span}, recorded by the disk"),
        })
    }
}

/// Names the disk page of a member of `pool`.
pub(super) fn disk_href(pool: &str, guid: u64) -> String {
    format!("{}/disks/{guid}", href("/pools/", pool))
}

/// `smart` is the reading, or why there is none.
pub(crate) fn disk(
    found: &Discovery,
    mut frame: Frame<'_>,
    pool: &str,
    guid: &str,
    (disks, seen): (&Disks, &Seen),
    smart: Result<Smart, String>,
) -> Response {
    let topology = reading(&found.status, &found.stale.status);
    let Some(data) = topology.data else {
        let message = topology.note("the pool topology").unwrap_or_default();
        return notice(
            found,
            frame,
            StatusCode::BAD_GATEWAY,
            "Disk".into(),
            message,
        );
    };
    let member = data.pools.get(pool).and_then(|root| {
        let vdev = root.member(guid)?;
        Some((vdev, names(root, disks).remove(&vdev.guid)?))
    });
    let Some((vdev, name)) = member else {
        return missing(found, frame, "Disk", guid);
    };
    let disk = device(vdev, disks);
    let (icon, kind) = look(vdev, disk.map(|d| &d.device));
    let (report, smart_note) = match smart {
        Ok(Smart::Report(report)) => (*report, None),
        Ok(other) => (Report::default(), Some(unread(&other).to_owned())),
        Err(note) => (Report::default(), Some(note)),
    };
    let findings = findings(vdev, &report);
    let device = disk.map(|d| &d.device);
    let known = known(vdev, device, seen);
    let said = known.as_ref().map(|(said, _)| said);
    let about = [
        said.and_then(|said| said.model.clone()),
        Some(kind),
        said.and_then(|said| said.bytes).map(iec),
        said.and_then(|said| said.serial.as_ref())
            .or(report.serial.as_ref())
            .map(|s| format!("serial number {s}")),
    ];
    let said_nothing = said.is_none_or(|said| said.serial.is_none());
    frame.title.clone_from(&name);
    frame.crumbs = vec![Crumb {
        label: format!("Pool {pool}"),
        href: href("/pools/", pool),
    }];
    let page_data = DiskPage {
        nav: nav(found, Some(pool), false),
        icon,
        full_name: (vdev.name != name).then_some(&vdev.name),
        name,
        path: vdev.path.as_deref(),
        state: &vdev.state,
        class: health(&vdev.state),
        about: about.into_iter().flatten().collect::<Vec<_>>().join(", "),
        remembered: known.and_then(|(_, at)| at).map(Moment::from),
        // The path that ZFS recorded is then all there is.
        nameless: disk.is_none() && said_nothing,
        verdict: match (findings.is_empty(), &smart_note) {
            (false, _) => None,
            (true, None) => Some("No known problems."),
            (true, Some(_)) => Some("ZFS reports no problems with this disk."),
        },
        findings,
        drive: device.map(|d| d.name.clone()),
        record: report
            .history
            .as_ref()
            .and_then(|history| Record::new(history, rfc3339(found.observed_at))),
        facts: facts(&report, device.map(|d| d.media)),
        tests: tests(&report),
        errors: errors(vdev),
        attributes: report.attributes,
        smart_note,
        frame,
    };
    page(StatusCode::OK, &page_data)
}

fn unread(smart: &Smart) -> &'static str {
    match smart {
        Smart::Missing => "SMART values need smartctl. Install the package smartmontools.",
        Smart::Asleep => "The disk is asleep. Zino does not wake it to read SMART values.",
        _ => "The disk or its controller offers no SMART values.",
    }
}

/// What the operator should act on, the most urgent first.
fn findings(vdev: &Vdev, report: &Report) -> Vec<String> {
    let mut found = Vec::new();
    match health(&vdev.state) {
        "bad" => found.push(
            "ZFS cannot use this disk. Check its cable and power, then replace it if it does not return.".into(),
        ),
        "off" => found.push("This disk is offline or removed, so its pool has less redundancy.".into()),
        "warn" => found.push("ZFS counted too many errors on this disk.".into()),
        _ => {}
    }
    found.extend(report.findings());
    if errors(vdev).iter().any(|count| !count.class.is_empty()) {
        found.push("ZFS counted errors on this disk. A bad cable can cause them too.".into());
    }
    found
}

fn facts(report: &Report, media: Option<Media>) -> Vec<Fact> {
    let mut facts = Vec::new();
    let mut add = |label, value: Option<String>, hint: String, bad: bool| {
        let class = if bad { "warn" } else { "" };
        facts.extend(value.map(|value| Fact {
            label,
            value,
            hint,
            class,
        }));
    };
    let warm = match media {
        Some(Media::Hdd) => "Fine below 50 °C",
        Some(Media::Ssd) => "Fine below 60 °C",
        Some(Media::Nvme) => "Fine below 70 °C",
        _ => "",
    };
    let celsius = report.celsius.map(|n| format!("{n} °C"));
    add("Temperature", celsius, warm.into(), false);
    let hours = report.hours.unwrap_or_default();
    // A year of 365.25 days has 8766 hours.
    let years = format!("{}.{} years", hours / 8766, hours % 8766 * 10 / 8766);
    add(
        "Powered on",
        report.hours.map(|n| plural(n, "hour")),
        years,
        false,
    );
    for (label, count) in [
        ("Unreadable sectors", report.pending),
        ("Media errors", report.media_errors),
    ] {
        let bad = count.is_some_and(|n| n > 0);
        add(
            label,
            count.map(|n| n.to_string()),
            "Should be 0".into(),
            bad,
        );
    }
    for (label, count, hint) in [
        ("Replaced sectors", report.reallocated, "Should not grow"),
        ("Cable errors", report.cable_errors, "Should not grow"),
    ] {
        add(label, count.map(|n| n.to_string()), hint.into(), false);
    }
    let worn = report.wear.is_some_and(|n| n >= 100);
    let wear = report.wear.map(|n| format!("{n} %"));
    add("Wear", wear, "100 % is the rated lifetime".into(), worn);
    add(
        "Written",
        report.written_bytes.map(iec),
        "Since first use".into(),
        false,
    );
    facts
}

fn tests(report: &Report) -> Vec<Test> {
    let tests = report.tests.iter().map(|test| Test {
        kind: test.kind.clone(),
        // The disk counts these hours in 16 bits, so an old one can lie in the future.
        ago: match report
            .hours
            .zip(test.hours)
            .map(|(now, then)| now.checked_sub(then))
        {
            Some(Some(hours)) => format!("{} of use ago", plural(hours, "hour")),
            _ => String::new(),
        },
        result: test.result.clone(),
        class: if test.passed == Some(false) {
            "bad"
        } else {
            ""
        },
    });
    tests.collect()
}

fn errors(vdev: &Vdev) -> Vec<Fact> {
    let counts = [
        ("Read", &vdev.read_errors),
        ("Write", &vdev.write_errors),
        ("Checksum", &vdev.checksum_errors),
    ];
    let counts = counts.into_iter().filter_map(|(label, count)| {
        let value = count.clone()?;
        Some(Fact {
            label,
            class: if value == "0" { "" } else { "bad" },
            value,
            hint: String::new(),
        })
    });
    counts.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_says_its_range_and_span() {
        let record = |minutes, celsius: &[Option<i8>]| {
            let celsius = celsius.to_vec();
            Record::new(&History { minutes, celsius }, String::new())
        };
        let short = record(30, &[Some(-2), None, Some(31)]).unwrap();
        assert_eq!(short.values, "-2 - 31");
        let text = "-2 to 31 °C in 1 hour, recorded by the disk";
        assert_eq!(short.summary, text);
        let hours = record(60, &[Some(30); 47]).unwrap();
        assert!(hours.summary.contains("in 47 hours,"));
        let days = record(60, &[Some(30); 48]).unwrap();
        assert!(days.summary.contains("in 2 days,"));
        assert!(record(60, &[None]).is_none());
    }
}
