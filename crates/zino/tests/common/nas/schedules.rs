//! Timers, a cron job and foreign tools of the invented NAS, relative to today.

use serde_json::json;

use super::documents::success;
use super::pools::now;
use zino_core::query::Run;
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

pub(super) fn times() -> Run {
    let now = now();
    let times = TIMERS.map(|(unit, service, _, last, next)| {
        let last = (now - last * HOUR) * 1_000_000;
        let next = (now + next * HOUR) * 1_000_000;
        json!({"next": next, "last": last, "unit": unit, "activates": service})
    });
    success(json!(times).to_string().into_bytes())
}

fn service(id: &str, state: &str, result: &str, began: Option<u64>) -> String {
    let began = began.map(|at| format!("@{at}")).unwrap_or_default();
    format!(
        "Id={id}\nLoadState=loaded\nActiveState={state}\nUnitFileState=static\nResult={result}\n\
         ExecMainStartTimestamp={began}\nConditionResult=yes\nConditionTimestamp={began}\n"
    )
}

pub(super) fn units() -> Run {
    let ago = |days: u64| Some(now() - days * 24 * HOUR);
    let timers = TIMERS.map(|(id, service, calendar, ..)| {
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
    let units: Vec<_> = timers.into_iter().chain(services).collect();
    success(units.join("\n").into_bytes())
}

pub(super) fn properties() -> Run {
    let unset = json!({"value": "-", "source": {"type": "NONE", "data": "-"}});
    let datasets = ["demo-media", "demo-backup"].map(|pool| {
        let properties = json!({"org.debian:periodic-trim": unset, "com.sun:auto-snapshot": unset});
        (pool.to_owned(), json!({"properties": properties}))
    });
    let datasets: serde_json::Map<_, _> = datasets.into_iter().collect();
    success(json!({ "datasets": datasets }).to_string().into_bytes())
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
