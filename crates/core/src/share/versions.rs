//! Former versions of files on Windows, from snapshots with a time in their name.

use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::dataset::Snapshots;

/// How far the time in a name may be from the creation of its snapshot.
const LATE: i64 = 600;

/// Which snapshots Samba shows. It knows one pattern per share.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Versions {
    /// The name of a snapshot with the fields of `strptime` in place of its time.
    pub format: String,
    /// Whether the names hold local time instead of UTC.
    pub local: bool,
}

impl Versions {
    /// Only what [`Versions::find`] writes, so that nothing else reaches Samba's file.
    pub(super) fn check(&self) -> Result<(), String> {
        let mut name = self.format.clone();
        for (field, sample) in [
            ("%Y", "2026"),
            ("%m", "11"),
            ("%d", "22"),
            ("%H", "13"),
            ("%M", "44"),
            ("%S", "55"),
        ] {
            name = name.replacen(field, sample, 1);
        }
        match time(&name) {
            Some((format, _)) if format == self.format => Ok(()),
            _ => Err(format!(
                "{} is no pattern for the names of snapshots.",
                self.format.escape_debug()
            )),
        }
    }

    /// The patterns of these snapshots and how many fit, the most common first.
    pub fn find(snapshots: &Snapshots) -> Vec<(Self, usize)> {
        let mut found = BTreeMap::new();
        for (name, created) in snapshots {
            let name = name.rsplit('@').next().unwrap_or(name);
            let Some((format, seconds)) = time(name) else {
                continue;
            };
            let created = created.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
            let created = created.as_secs().cast_signed();
            let entry = found.entry(format).or_insert((0, i64::MIN, false));
            entry.0 += 1;
            // The latest one tells best what the program writes now.
            if created >= entry.1 {
                (entry.1, entry.2) = (created, (created - seconds).abs() > LATE);
            }
        }
        let patterns = found.into_iter();
        let patterns = patterns.map(|(format, (count, _, local))| (Self { format, local }, count));
        let mut patterns: Vec<_> = patterns.collect();
        patterns.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        patterns
    }
}

/// `COUNT` digits at the start as a number, and the rest.
fn digits<const COUNT: usize>(text: &str) -> Option<(i64, &str)> {
    let (number, rest) = text.split_at_checked(COUNT)?;
    let plain = number.bytes().all(|b| b.is_ascii_digit());
    plain.then(|| Some((number.parse().ok()?, rest)))?
}

/// One of a few separators at the start, and the rest.
fn separator<'a>(text: &'a str, known: &[char]) -> (&'a str, &'a str) {
    text.split_at(usize::from(text.starts_with(known)))
}

/// Hours, minutes and perhaps seconds: their pattern, the seconds of the day and the rest.
fn clock(text: &str) -> Option<(String, i64, &str)> {
    let (hour, rest) = digits::<2>(text)?;
    let (between, rest) = separator(rest, &['-', ':', '.', '_']);
    let (minute, rest) = digits::<2>(rest)?;
    let sound = hour < 24 && minute < 60;
    let (format, seconds) = (format!("%H{between}%M"), hour * 3600 + minute * 60);
    let more = rest.strip_prefix(between).and_then(digits::<2>);
    match more.filter(|(second, _)| *second < 60) {
        Some((second, rest)) if sound => {
            Some((format!("{format}{between}%S"), seconds + second, rest))
        }
        _ => sound.then_some((format, seconds, rest)),
    }
}

/// The pattern of a name and its time in seconds since 1970, read as UTC.
fn time(name: &str) -> Option<(String, i64)> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-.:".contains(c);
    if !name.chars().all(plain) {
        return None;
    }
    (0..name.len()).find_map(|at| {
        let (before, text) = name.split_at(at);
        // The end of a longer number is no year.
        if before.ends_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let (year, rest) = digits::<4>(text)?;
        let (between, rest) = separator(rest, &['-', '.', '_']);
        let (month, rest) = digits::<2>(rest)?;
        let (day, rest) = digits::<2>(rest.strip_prefix(between)?)?;
        if !((1970..2100).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)) {
            return None;
        }
        let days = days(year, month, day);
        let date = format!("{before}%Y{between}%m{between}%d");
        let (gap, after) = separator(rest, &['-', '_', '.', 'T']);
        Some(match clock(after) {
            Some((clock, seconds, rest)) => {
                (format!("{date}{gap}{clock}{rest}"), days * 86400 + seconds)
            }
            None => (format!("{date}{rest}"), days * 86400),
        })
    })
}

/// Days since 1970 in the Gregorian calendar.
fn days(year: i64, month: i64, day: i64) -> i64 {
    // The year begins in March, so that a leap day is its last.
    let (year, month) = match month {
        ..=2 => (year - 1, month + 9),
        _ => (year, month - 3),
    };
    year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 719_469
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_found_in_the_names_that_common_programs_write() {
        // `date -u -d '2026-12-20 10:00' +%s`
        let ten = 1_797_760_800;
        for (name, format, seconds) in [
            ("auto-2026-12-20-1000", "auto-%Y-%m-%d-%H%M", ten),
            (
                "autosnap_2026-12-20_10:00:05_daily",
                "autosnap_%Y-%m-%d_%H:%M:%S_daily",
                ten + 5,
            ),
            (
                "zfs-auto-snap_hourly-2026-12-20-1017",
                "zfs-auto-snap_hourly-%Y-%m-%d-%H%M",
                ten + 17 * 60,
            ),
            ("20261220T100000", "%Y%m%dT%H%M%S", ten),
            ("2026-12-20", "%Y-%m-%d", ten - 36000),
            ("a.2026.12.20.x", "a.%Y.%m.%d.x", ten - 36000),
            // No time of the day.
            ("d-2026-12-20-9900", "d-%Y-%m-%d-9900", ten - 36000),
            ("d-2026-12-20-2400", "d-%Y-%m-%d-2400", ten - 36000),
            ("d-2026-12-20-1060", "d-%Y-%m-%d-1060", ten - 36000),
            ("d-2026-12-20-990000", "d-%Y-%m-%d-990000", ten - 36000),
            ("d-2026-12-20-1000-99", "d-%Y-%m-%d-%H%M-99", ten),
            ("d-2026-12-20-10:00:60", "d-%Y-%m-%d-%H:%M:60", ten),
            ("leap-2024-02-29-0000", "leap-%Y-%m-%d-%H%M", 1_709_164_800),
            ("new-2024-03-01-0000", "new-%Y-%m-%d-%H%M", 1_709_251_200),
        ] {
            assert_eq!(time(name), Some((format.into(), seconds)), "{name}");
            let found = Versions {
                format: format.into(),
                local: false,
            };
            assert_eq!(found.check(), Ok(()), "{format}");
        }
        for name in [
            "before-upgrade",
            "2026",
            "12026-12-20",
            "v-2026-13-20",
            "v-2026-12-32",
            "v-2026-12-00",
            "v-1026-12-20",
            "2026-12.20",
            "a b-2026-12-20",
            "über-2026-12-20",
        ] {
            assert_eq!(time(name), None, "{name}");
        }
    }

    #[test]
    fn only_a_pattern_that_a_name_could_have_is_written() {
        for format in [
            "",
            "auto",
            "%Y",
            "auto-%Y-%m-%d-%H%M%M",
            "%Y-%m-%d\n   root preexec = x",
            "%Y-%m-%d %H",
            "%Y-%m-%d%u",
            "%d-%m-%Y",
            "2026-%m-%d",
        ] {
            let pattern = Versions {
                format: format.into(),
                local: false,
            };
            assert!(pattern.check().is_err(), "{format}");
        }
    }

    #[test]
    fn patterns_come_with_their_number_and_their_clock() {
        let at = |name: &str, seconds| {
            let time = UNIX_EPOCH + Duration::from_secs(seconds);
            (format!("tank/media@{name}"), time)
        };
        let ten = 1_797_760_800;
        let snapshots = Snapshots::from([
            at("auto-2026-12-20-1000", ten + LATE.unsigned_abs()),
            // An hour east of Greenwich.
            at("day_2026-12-20_11:00", ten),
            at("day_2026-12-21_11:00", ten + 86400),
            // Someone changed the clock of the program since.
            at("day_2026-12-19_10:00", ten - 86400),
            at("before-upgrade", ten),
        ]);
        let pattern = |format: &str, local| Versions {
            format: format.into(),
            local,
        };
        assert_eq!(
            Versions::find(&snapshots),
            [
                (pattern("day_%Y-%m-%d_%H:%M", true), 3),
                (pattern("auto-%Y-%m-%d-%H%M", false), 1)
            ]
        );
    }
}
