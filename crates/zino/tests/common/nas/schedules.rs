//! Timers, a cron job and foreign tools of the invented NAS, relative to today.

use serde_json::json;

use super::super::selftests::SelfTests;
use super::super::timers::{cron, timer};
use super::State;
use super::documents::success;
use super::pools::now;
use zino_core::query::Run;
use zino_core::schedule::snapshots::TIMER;
use zino_core::schedule::timer::{JOBS, Job};
use zino_core::schedule::{CRON, Files, SANOID, SANOID_DEFAULTS, SMARTD};

const HOUR: u64 = 60 * 60;

/// Each timer with its service, calendar and the hours since its last and until its next run.
const TIMERS: [(&str, &str, &str, u64, u64); 4] = [
    (
        "zfs-scrub-monthly@demo-backup.timer",
        "zfs-scrub@demo-backup.service",
        "*-*-01 00:00:00",
        10 * 24,
        20 * 24,
    ),
    (
        "zfs-trim-weekly@demo-media.timer",
        "zfs-trim@demo-media.service",
        "Mon *-*-* 00:00:00",
        3 * 24,
        4 * 24,
    ),
    (
        "usb-disk.timer",
        "zfs-scrub@demo-usb.service",
        "Sat *-*-* 03:00:00",
        2 * 24,
        5 * 24,
    ),
    ("sanoid.timer", "sanoid.service", "*-*-* *:00:00", 1, 1),
];

/// The timers of the start that are still on, and those switched on since, without a run.
fn on(state: &State) -> Vec<(String, String, String, Option<u64>, u64)> {
    let switched = &state.timers;
    let date = |id: &str, packaged: &str| {
        state
            .self_tests
            .units
            .date(id)
            .unwrap_or(packaged)
            .to_owned()
    };
    let first = TIMERS.iter().filter(|(id, ..)| !switched.contains_key(*id));
    let first = first.map(|(id, service, calendar, last, next)| {
        let last = Some(now() - last * HOUR);
        let next = now() + next * HOUR;
        (
            (*id).to_owned(),
            (*service).to_owned(),
            date(id, calendar),
            last,
            next,
        )
    });
    let since = switched.iter().filter(|(_, on)| **on).map(|(id, _)| {
        let instance = id.trim_end_matches(".timer");
        let service = instance.replace("-weekly", "").replace("-monthly", "");
        let calendar = match instance.contains("-weekly") {
            true => "Mon *-*-* 00:00:00",
            false => "*-*-01 00:00:00",
        };
        let service = format!("{service}.service");
        (
            id.clone(),
            service,
            date(id, calendar),
            None,
            now() + 5 * 24 * HOUR,
        )
    });
    first.chain(since).collect()
}

/// The monthly scrub of `demo-media` was on long ago.
pub(super) fn used(timer: &str) -> Option<u64> {
    (timer == "zfs-scrub-monthly@demo-media.timer").then(|| now() - 40 * 24 * HOUR)
}

/// Disks by the node of their member. The old one of a pool has gone.
pub(super) fn self_tests() -> SelfTests {
    let mut tests = SelfTests::default();
    let disks = [
        "sda", "sdb", "sdc", "sdd", "sde", "sdf", "sdg", "nvme0n1", "nvme1n1",
    ];
    for (index, disk) in disks.into_iter().enumerate() {
        let (bus, part) = match disk.starts_with("nvme") {
            true => ("nvme", "p1"),
            false => ("ata", "1"),
        };
        let name = format!("{bus}-Invented_disk_EXAMPLE100{index}");
        tests.names.insert(name, disk.into());
        let wwn = format!("wwn-0x5000c500a1b2c3{index:02}");
        tests.names.insert(wwn, disk.into());
        tests
            .nodes
            .insert(format!("/dev/{disk}{part}"), disk.into());
    }
    tests
}

pub(super) fn times(state: &State) -> Run {
    let times = on(state).into_iter().map(|(unit, service, _, last, next)| {
        let last = last.map(|at| at * 1_000_000);
        json!({"next": next * 1_000_000, "last": last, "unit": unit, "activates": service})
    });
    let tests = state.self_tests.active.iter().map(|unit| {
        let days = if unit.contains("-short@") { 3 } else { 11 };
        json!({"next": (now() + days * 24 * HOUR) * 1_000_000, "last": null, "unit": unit})
    });
    let snapshots = state.snapshots.active.then(|| {
        let (last, next) = (now() - 300, now() + 600);
        json!({"next": next * 1_000_000, "last": last * 1_000_000, "unit": TIMER})
    });
    let times: Vec<_> = times.chain(tests).chain(snapshots).collect();
    success(json!(times).to_string().into_bytes())
}

fn service(id: &str, state: &str, result: &str, began: Option<u64>) -> String {
    let began = began.map(|at| format!("@{at}")).unwrap_or_default();
    format!(
        "Id={id}\nLoadState=loaded\nActiveState={state}\nUnitFileState=static\nResult={result}\n\
         ExecMainStartTimestamp={began}\nConditionResult=yes\nConditionTimestamp={began}\n"
    )
}

pub(super) fn units(state: &State) -> Run {
    let ago = |days: u64| Some(now() - days * 24 * HOUR);
    let timers = on(state).into_iter().map(|(id, service, calendar, ..)| {
        format!(
            "Id={id}\nLoadState=loaded\nActiveState=active\nUnitFileState=enabled\n\
             Unit={service}\nTimersCalendar={{ OnCalendar={calendar} ; next_elapse=@9 }}\n"
        )
    });
    let services = [
        // The host restarted since, and the journal only has the start.
        service("zfs-scrub@demo-backup.service", "inactive", "success", None),
        service("zfs-trim@demo-media.service", "inactive", "success", ago(3)),
        service("zfs-scrub@demo-usb.service", "failed", "exit-code", ago(2)),
        service("sanoid.service", "inactive", "success", None),
        service("cron.service", "active", "success", ago(9)),
        service("smartmontools.service", "active", "success", ago(9)),
    ];
    let tests = [state.self_tests.units(&[])].into_iter();
    let snapshots = [state.snapshots.units()].into_iter();
    let units: Vec<_> = timers
        .chain(services)
        .chain(tests)
        .chain(snapshots)
        .collect();
    success(units.join("\n").into_bytes())
}

pub(super) fn pool_timers(state: &State, names: &[String]) -> Run {
    let on: Vec<_> = on(state).into_iter().map(|(id, ..)| id).collect();
    let timers = names
        .iter()
        .map(|id| timer(id, [on.contains(id); 2], &state.self_tests.units.show(id)));
    let units: Vec<_> = timers.chain([cron(true)]).collect();
    success(units.join("\n").into_bytes())
}

impl State {
    pub(super) fn schedule_properties(&self) -> Run {
        let [scrub, trim] = JOBS.map(Job::property);
        let names = [scrub, trim, "com.sun:auto-snapshot"];
        let datasets = self.datasets.iter().map(|(name, entry)| {
            let properties = names.map(|name| {
                let value = entry.other.get(name).map_or("-", String::as_str);
                (name.to_owned(), json!({ "value": value }))
            });
            let properties: serde_json::Map<_, _> = properties.into_iter().collect();
            (name.clone(), json!({ "properties": properties }))
        });
        let datasets: serde_json::Map<_, _> = datasets.collect();
        success(json!({ "datasets": datasets }).to_string().into_bytes())
    }
}

pub(super) fn files() -> Files {
    let cron = "PATH=/usr/sbin:/usr/bin\n# Scrub the second Sunday of every month.\n\
        24 0 8-14 * * root if [ $(date +\\%w) -eq 0 ] && [ -x /usr/lib/zfs-linux/scrub ]; then /usr/lib/zfs-linux/scrub; fi\n";
    let sanoid = "[demo-media/homes]\nuse_template = production\nrecursive = yes\n\
        [demo-media/old]\nhourly = 1\n[template_production]\nhourly = 24\n\
        daily = 30\nmonthly = 3\n";
    let defaults = "[template_default]\nrecursive =\nuse_template =\nautoprune = yes\n\
        frequently = 0\nhourly = 48\ndaily = 90\nweekly = 0\nmonthly = 6\nyearly = 0\n\
        autosnap = 1\n";
    let smartd = "DEVICESCAN -a -s (S/../.././02|L/../../6/03) -m root\n";
    let files = [
        (CRON, cron),
        (SANOID, sanoid),
        (SANOID_DEFAULTS, defaults),
        (SMARTD, smartd),
    ];
    files.map(|(path, text)| (path, Ok(text.into()))).into()
}
