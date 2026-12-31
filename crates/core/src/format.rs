//! Human-readable units and UTC timestamps shared by the terminal and browser.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serializer;

/// Control characters, line separators and direction marks that can hide or
/// reorder text. Names with them are escaped for display and refused as input.
pub fn misleading(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `1 hour`, `2 hours`; for nouns with a plain plural.
pub fn plural(count: u64, noun: &str) -> String {
    let ending = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{ending}")
}

pub fn duration(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        _ => format!("{} h {} min", secs / 3600, secs / 60 % 60),
    }
}

/// Seconds since 1970; 0 for a clock that is set before.
pub fn unix(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// How long before `now` something was, in its largest unit.
pub fn ago(now: u64, then: u64) -> String {
    match now.saturating_sub(then) {
        0..60 => "just now".into(),
        secs @ 60..3600 => format!("{} min ago", secs / 60),
        secs @ 3600..86400 => format!("{} h ago", secs / 3600),
        secs => format!("{} ago", plural(secs / 86400, "day")),
    }
}

/// Binary units with one decimal, e.g. `960.0 MiB`.
pub fn iec(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    // Halves round up, as in the scripts; formatting alone would round them to even.
    format!("{:.1} {}", (value * 10.0).round() / 10.0, UNITS[unit])
}

const PREFIXES: &str = "KMGTPE";

/// An exact size in the shortest binary unit, e.g. `3T`; [`size_bytes`] reads it back.
pub fn size(bytes: u64) -> String {
    let power = (bytes.trailing_zeros() / 10).min(6) as usize;
    match power.checked_sub(1).and_then(|i| PREFIXES.chars().nth(i)) {
        Some(prefix) if bytes > 0 => format!("{}{prefix}", bytes >> (10 * power)),
        _ => bytes.to_string(),
    }
}

/// How many percent of `whole` a size is, with one decimal if it is not 0.
pub fn percent(bytes: u64, whole: u64) -> String {
    let text = format!("{:.1}", bytes as f64 * 100.0 / whole as f64);
    text.strip_suffix(".0").unwrap_or(&text).into()
}

/// `50` or `12.5` percent of `whole`, rounded down to whole MiB. Only above 0 and at most 100,
/// and only if a MiB is left.
pub fn percent_bytes(text: &str, whole: u64) -> Option<u64> {
    let (number, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !digits(number) || !digits(fraction) || fraction.len() > 9 {
        return None;
    }
    // Exact, where a float could lose a MiB.
    let hundred = 100 * 10_u128.pow(fraction.len() as u32);
    let part: u128 = format!("{number}{fraction}").parse().ok()?;
    let part = Some(part).filter(|part| *part <= hundred)?;
    let bytes = u64::try_from(u128::from(whole) * part / hundred).ok()?;
    Some(bytes >> 20 << 20).filter(|bytes| *bytes > 0)
}

/// The nearest whole number of bytes to `8` or `0.5` GiB.
pub fn gib_bytes(text: &str) -> Option<u64> {
    let digits = text.bytes().all(|b| b == b'.' || b.is_ascii_digit());
    let gib: f64 = text.parse().ok().filter(|_| digits)?;
    // Every host has less, and the number below stays exact.
    (gib <= f64::from(1 << 20)).then(|| (gib * f64::from(1 << 30)).round() as u64)
}

/// Bytes from `1024`, `500G`, `1.5 TiB` or `16k`. Units are binary, as in OpenZFS.
/// A fraction that is not a whole number of bytes is refused, never rounded.
pub fn size_bytes(text: &str) -> Option<u64> {
    let text = text.trim();
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(end);
    let unit = unit.trim_start().to_ascii_uppercase();
    let power = match unit.chars().next() {
        None => 0,
        Some(_) if unit == "B" => 0,
        Some(prefix) if matches!(&unit[prefix.len_utf8()..], "" | "B" | "IB") => {
            PREFIXES.find(prefix)? + 1
        }
        Some(_) => return None,
    };
    let (whole, fraction) = match number.split_once('.') {
        Some((whole, fraction)) if (1..=12).contains(&fraction.len()) => (whole, fraction),
        Some(_) => return None,
        None => (number, ""),
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !digits(whole) || !digits(fraction) {
        return None;
    }
    let scale = 10u128.pow(u32::try_from(fraction.len()).ok()?);
    let value: u128 = format!("{whole}{fraction}").parse().ok()?;
    let bytes = value.checked_mul(1 << (10 * power))?;
    (bytes % scale == 0)
        .then(|| u64::try_from(bytes / scale).ok())
        .flatten()
}

/// UTC timestamp with second precision.
pub fn rfc3339(time: SystemTime) -> String {
    let secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let (year, month, day) = civil(days);
    let (h, m, s) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}Z")
}

/// Year, month and day of the date that many days after 1970-01-01.
pub(crate) fn civil(days: u64) -> (i64, i64, i64) {
    // Howard Hinnant's days-to-civil algorithm.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// An argument as a shell reads it back.
pub fn quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/@=_-.:".contains(&b))
    {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// For JSON: JavaScript numbers lose precision above 2^53.
pub(crate) fn decimal_string<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_time_since_something_uses_its_largest_unit() {
        for (secs, text) in [
            (0, "just now"),
            (59, "just now"),
            (60, "1 min ago"),
            (3599, "59 min ago"),
            (3600, "1 h ago"),
            (86399, "23 h ago"),
            (86400, "1 day ago"),
            (7 * 86400, "7 days ago"),
        ] {
            assert_eq!(ago(1_797_480_000, 1_797_480_000 - secs), text);
        }
        // A clock that was set back.
        assert_eq!(ago(5, 9), "just now");
    }

    #[test]
    fn binary_units() {
        assert_eq!(iec(0), "0 B");
        assert_eq!(iec(1023), "1023 B");
        assert_eq!(iec(1024), "1.0 KiB");
        assert_eq!(iec(125_952), "123.0 KiB");
        assert_eq!(iec(1_006_632_960), "960.0 MiB");
        assert_eq!(iec(u64::MAX), "16.0 EiB");
    }

    #[test]
    fn a_share_becomes_whole_mebibytes() {
        let whole = (6 << 30) + 4096;
        for (text, mib) in [
            ("100", Some(6144)),
            ("50", Some(3072)),
            ("12.5", Some(768)),
            ("33.3", Some(2045)),
            ("050.0", Some(3072)),
            ("0.017", Some(1)),
            ("0.016", None),
            ("0", None),
            ("100.1", None),
            ("-5", None),
            ("1e1", None),
            (".5", None),
            ("50%", None),
            ("", None),
        ] {
            let bytes = mib.map(|mib: u64| mib << 20);
            assert_eq!(percent_bytes(text, whole), bytes, "{text}");
        }
        assert_eq!(percent_bytes("100", u64::MAX), Some(u64::MAX >> 20 << 20));
        assert_eq!(percent(3 << 30, 6 << 30), "50");
        assert_eq!(percent(2045 << 20, 6 << 30), "33.3");
        assert_eq!(percent(8 << 30, 6 << 30), "133.3");
    }

    #[test]
    fn sizes_are_exact_in_both_directions() {
        for (text, bytes) in [
            ("0", 0),
            ("512", 512),
            ("512B", 512),
            ("16k", 16 << 10),
            ("500G", 500 << 30),
            ("500GB", 500 << 30),
            (" 1.5 TiB ", 1_649_267_441_664),
            ("0.5K", 512),
            ("18446744073709551615", u64::MAX),
        ] {
            assert_eq!(size_bytes(text), Some(bytes), "{text}");
        }
        for text in [
            "",
            "K",
            ".5K",
            "1.",
            "1..5K",
            "1.5",
            "0.1K",
            "-1",
            "+1",
            "1e3",
            "1X",
            "1KK",
            "1Ki",
            "16E",
            "1,5T",
            "1 000",
            "18446744073709551616",
            "1.0000000000000K",
            "１K",
            "1µ",
            "999999999999999999999999999999999999999E",
        ] {
            assert_eq!(size_bytes(text), None, "{text}");
        }
        for (bytes, text) in [
            (0, "0"),
            (1000, "1000"),
            (1536, "1536"),
            (3 << 40, "3T"),
            (1 << 20, "1M"),
            (1 << 63, "8E"),
        ] {
            assert_eq!(size(bytes), text);
            assert_eq!(size_bytes(text), Some(bytes));
        }
    }

    #[test]
    fn utc_timestamps() {
        let at = |secs| rfc3339(UNIX_EPOCH + Duration::from_secs(secs));
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(at(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(at(1_797_552_000), "2026-12-18T00:00:00Z");
        assert_eq!(at(4_102_444_799), "2099-12-31T23:59:59Z");
    }

    #[test]
    fn durations_round_down() {
        assert_eq!(duration(0), "0 s");
        assert_eq!(duration(59), "59 s");
        assert_eq!(duration(60), "1 min");
        assert_eq!(duration(3_900), "1 h 5 min");
    }
}
