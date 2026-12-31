//! What the NAS holds at the start.

use super::{GIB, State, TIB};
use zino_core::change::{Setting, in_subtree};

/// Midnight before the synthetic scrub; every snapshot time derives from it.
const TODAY: u64 = 1_797_552_000;
const DAY: u64 = 86_400;

/// Name below the pool and live data in GiB.
const MEDIA: [(&str, u64); 36] = [
    ("documents", 12),
    ("documents/family", 38),
    ("documents/finance", 9),
    ("documents/scans", 64),
    ("downloads", 86),
    ("exchange", 23),
    ("homes", 1),
    ("homes/alex", 210),
    ("homes/kim", 145),
    ("homes/sam", 88),
    ("library", 1),
    ("library/audiobooks", 118),
    ("library/films", 1420),
    ("library/music", 312),
    ("library/series", 1080),
    ("machines", 1),
    ("machines/build", 41),
    ("machines/home-assistant", 18),
    ("machines/mail", 27),
    ("machines/windows", 96),
    ("photos", 240),
    ("photos/2024", 170),
    ("photos/2025", 195),
    ("photos/raw", 410),
    ("private", 2),
    ("private/contracts", 3),
    ("private/journal", 1),
    ("projects", 4),
    ("projects/website", 6),
    ("projects/zino", 14),
    ("projects/zino-review", 1),
    ("timemachine", 1),
    ("timemachine/alex-laptop", 260),
    ("timemachine/kim-laptop", 190),
    ("vault", 7),
    ("vm", 20),
];

const BACKUP: [(&str, u64); 6] = [
    ("offsite", 1),
    ("offsite/databases", 74),
    ("replica", 1),
    ("replica/documents", 121),
    ("replica/homes", 440),
    ("replica/photos", 1015),
];

pub(super) fn seed(state: &mut State) {
    let set = |state: &mut State, name: &str, setting: Setting, value: String| {
        if let Some(entry) = state.datasets.get_mut(name) {
            entry.local.insert(setting, value);
        }
    };
    state.add("demo-media", GIB).mountpoint = Some("/srv/media".into());
    for (name, gib) in MEDIA {
        state.add(format!("demo-media/{name}"), gib * GIB);
    }
    let backup = state.add("demo-backup", GIB);
    backup.mountpoint = Some("none".into());
    // Its own timer scrubs it.
    let left = ("org.debian:periodic-scrub".into(), "disable".into());
    backup.other.extend([left]);
    for (name, gib) in BACKUP {
        state.add(format!("demo-backup/{name}"), gib * GIB);
    }
    for (name, setting, value) in [
        ("demo-media", Setting::Compression, "lz4".to_owned()),
        ("demo-media", Setting::Atime, "off".into()),
        ("demo-media/documents", Setting::Compression, "zstd".into()),
        (
            "demo-media/documents/scans",
            Setting::Quota,
            (200 * GIB).to_string(),
        ),
        (
            "demo-media/homes/alex",
            Setting::Quota,
            (500 * GIB).to_string(),
        ),
        (
            "demo-media/homes/kim",
            Setting::Quota,
            (500 * GIB).to_string(),
        ),
        (
            "demo-media/homes/sam",
            Setting::Quota,
            (250 * GIB).to_string(),
        ),
        ("demo-media/library", Setting::Recordsize, "1048576".into()),
        ("demo-media/photos", Setting::Quota, (3 * TIB).to_string()),
        ("demo-media/projects/zino", Setting::Atime, "on".into()),
        (
            "demo-media/timemachine",
            Setting::Reservation,
            (500 * GIB).to_string(),
        ),
        ("demo-backup/replica", Setting::Compression, "zstd".into()),
    ] {
        set(state, name, setting, value);
    }
    for (name, gib) in [
        ("machines/build", 80),
        ("machines/home-assistant", 32),
        ("machines/mail", 40),
        ("machines/windows", 120),
        ("vm", 64),
    ] {
        if let Some(entry) = state.datasets.get_mut(&format!("demo-media/{name}")) {
            entry.volume = Some(gib * GIB);
        }
    }
    for (name, loaded) in [("demo-media/private", false), ("demo-media/vault", true)] {
        if let Some(entry) = state.datasets.get_mut(name) {
            entry.key = Some(loaded);
        }
    }
    for (name, entry) in &mut state.datasets {
        entry.unmounted = in_subtree(name, "demo-media/private");
    }
    snapshots(state);
}

fn snapshots(state: &mut State) {
    state.snap(
        "demo-media/photos",
        "monthly-2026-11",
        TODAY - 17 * DAY,
        9 * GIB,
    );
    state.snap(
        "demo-media/photos",
        "weekly-2026-50",
        TODAY - 4 * DAY,
        2 * GIB,
    );
    state.snap("demo-media/photos", "daily", TODAY, GIB / 3);
    for name in [
        "documents/family",
        "documents/finance",
        "homes/alex",
        "homes/kim",
        "homes/sam",
        "projects/website",
        "vault",
    ] {
        for back in (0..7).rev() {
            let used = (back + 1) * GIB / 5;
            let day = format!("daily-2026-12-{:02}", 18 - back);
            state.snap(
                &format!("demo-media/{name}"),
                &day,
                TODAY - back * DAY,
                used,
            );
        }
    }
    let project = "demo-media/projects/zino";
    state.snap(project, "before-refactor", TODAY - 9 * DAY, GIB);
    state.snap(project, "release-check", TODAY - 2 * DAY, GIB / 4);
    if let Some(entry) = state.datasets.get_mut(project)
        && let Some(snapshot) = entry.snapshots.get_mut("release-check")
    {
        snapshot.holds = 1;
    }
    if let Some(entry) = state.datasets.get_mut("demo-media/projects/zino-review") {
        entry.origin = Some(format!("{project}@before-refactor"));
    }
    for name in ["documents", "homes", "photos"] {
        state.snap(
            &format!("demo-backup/replica/{name}"),
            "received-2026-12-17",
            TODAY - DAY,
            GIB,
        );
    }
}
