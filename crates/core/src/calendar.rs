//! Dates in the calendar syntax of systemd, such as `Sat 03:00`.
//!
//! systemd alone decides what they mean. The rules here only make sure that a text can be
//! nothing else than such an expression, wherever it is written.

use serde::{Deserialize, Serialize};

use crate::query::{Query, Run, Runner};
use crate::zpool::ReadError;

/// Longer than any expression with a list of dates that somebody would type.
pub const MAX_LENGTH: usize = 128;
/// How many dates a preview shows.
pub const DATES: usize = 3;

/// One line of the characters that an expression needs. None of them can start a comment or
/// another setting, continue the line, or stand for something else in a unit file, as `%` does.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Calendar(String);

/// Why a text is no schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    Empty,
    TooLong,
    Character,
    /// Five fields or a name such as `@weekly`, as a crontab has them.
    Cron,
    /// systemd cannot parse it.
    Unknown,
    /// It has no date in the future.
    Never,
    /// systemd did not answer.
    Read(ReadError),
}

impl Calendar {
    pub fn parse(text: &str) -> Result<Self, Refused> {
        let allowed = |b: u8| b.is_ascii_alphanumeric() || b" *-,.:/~_+".contains(&b);
        match text {
            "" => Err(Refused::Empty),
            _ if text.len() > MAX_LENGTH => Err(Refused::TooLong),
            _ if like_cron(text) => Err(Refused::Cron),
            _ if !text.bytes().all(allowed) => Err(Refused::Character),
            _ => Ok(Self(text.into())),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Calendar {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(&text).map_err(|_| "not a calendar expression")
    }
}

impl From<Calendar> for String {
    fn from(calendar: Calendar) -> Self {
        calendar.0
    }
}

/// systemd knows at most four parts: days of the week, date, time and time zone.
fn like_cron(text: &str) -> bool {
    let fields: Vec<_> = text.split_ascii_whitespace().collect();
    let number = |field: &&str| field.bytes().all(|b| b"0123456789*,-/".contains(&b));
    text.starts_with('@') || fields.len() >= 5 && fields[..2].iter().all(number)
}

/// One date, as systemd prints it in the time zone of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Date {
    pub shown: String,
    /// Seconds since the epoch.
    pub at: u64,
}

/// What systemd makes of an expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dates {
    /// The same in full, such as `Sat *-*-* 03:00:00`. A unit shows its calendar like this.
    pub normal: Calendar,
    /// The next ones, at least one and at most [`DATES`].
    pub next: Vec<Date>,
}

impl Dates {
    /// Read the answer to `Query::Calendar` or `Query::CalendarSince`.
    pub fn read(run: &Run) -> Result<Self, Refused> {
        let (stdout, _) = run.capture().complete().map_err(|error| match error {
            // systemd-analyze fails only on an expression that it cannot parse.
            ReadError::CommandFailed => Refused::Unknown,
            error => Refused::Read(error),
        })?;
        let unclear = Refused::Read(ReadError::InvalidOutput);
        let text = std::str::from_utf8(stdout).map_err(|_| unclear)?;
        let (mut normal, mut next) = (None, Vec::<Date>::new());
        for line in text.lines() {
            let Some((name, value)) = line.trim().split_once(": ") else {
                continue;
            };
            let value = value.trim();
            match name {
                "Normalized form" => {
                    normal = Some(Calendar::parse(value).map_err(|why| match why {
                        Refused::TooLong => why,
                        _ => unclear,
                    })?);
                }
                "Next elapse" if value == "never" => return Err(Refused::Never),
                // On a host in UTC there is no line of its own for it.
                "(in UTC)" => next.last_mut().ok_or(unclear)?.at = utc(value).ok_or(unclear)?,
                _ if name == "Next elapse" || name.starts_with("Iter") => next.push(Date {
                    shown: value.into(),
                    at: utc(value).unwrap_or_default(),
                }),
                _ => {}
            }
        }
        // Zero is a date whose time in UTC was missing.
        match normal {
            Some(normal) if !next.is_empty() && next.iter().all(|date| date.at != 0) => {
                Ok(Self { normal, next })
            }
            _ => Err(unclear),
        }
    }

    /// Whether two of the next dates lie less than `seconds` apart.
    pub fn closer_than(&self, seconds: u64) -> bool {
        let mut pairs = self.next.windows(2);
        pairs.any(|pair| pair[1].at.saturating_sub(pair[0].at) < seconds)
    }

    /// How many dates are left, if they end.
    pub fn ends_after(&self) -> Option<usize> {
        Some(self.next.len()).filter(|count| *count < DATES)
    }
}

/// Ask systemd for the next dates.
pub async fn dates(runner: &impl Runner, calendar: Calendar) -> Result<Dates, Refused> {
    Dates::read(&runner.run(Query::Calendar(calendar)).await)
}

/// Seconds since the epoch for `Sat 2027-01-02 02:00:00 UTC`.
fn utc(text: &str) -> Option<u64> {
    let [_, date, time, "UTC"] = text.split(' ').collect::<Vec<_>>()[..] else {
        return None;
    };
    let numbers = |text: &str, separator| -> Option<[i64; 3]> {
        let parts = text
            .split(separator)
            .map(|part| part.parse::<u16>().ok().map(i64::from));
        parts.collect::<Option<Vec<_>>>()?.try_into().ok()
    };
    let [year, month, day] = numbers(date, '-')?;
    let [hour, minute, second] = numbers(time, ':')?;
    // Howard Hinnant's civil-to-days algorithm.
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(((days * 24 + hour) * 60 + minute) * 60 + second).ok()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;
    use crate::format::rfc3339;

    #[test]
    fn a_text_is_one_line_of_harmless_characters() {
        for good in [
            "Sat 03:00",
            "*-*-01 02:30",
            "Sun *-*-08..14 00:24",
            "Mon,Fri *-*~07/1 03:00:00.5",
            "weekly",
            "Sat 03:00 America/New_York",
            "03:00 Etc/GMT+5",
        ] {
            assert_eq!(Calendar::parse(good).unwrap().as_str(), good);
        }
        for bad in [
            "Sat 03:00\n",
            "Sat 03:00\nUnit=reboot.target",
            "Sat 03:00\r",
            "Sat\t03:00",
            "Sat 03:00 \\",
            "Sat 03:00 %i",
            "Sat 03:00;",
            "Sat 03:00 # daily",
            "[Service]",
            "OnCalendar=daily",
            "\"daily\"",
            "Sat 03:00\0",
            "$(reboot)",
            "Sa\u{442} 03:00",
        ] {
            assert_eq!(Calendar::parse(bad), Err(Refused::Character), "{bad:?}");
            assert!(serde_json::from_value::<Calendar>(bad.into()).is_err());
        }
        assert_eq!(Calendar::parse(""), Err(Refused::Empty));
        assert!(Calendar::parse(&"1".repeat(MAX_LENGTH)).is_ok());
        let long = "1".repeat(MAX_LENGTH + 1);
        assert_eq!(Calendar::parse(&long), Err(Refused::TooLong));
    }

    #[test]
    fn a_line_for_cron_is_told_apart() {
        for cron in [
            "24 0 8-14 * *",
            "0 3 * * 6",
            "*/15 * * * *",
            "0 3 * * sat root zpool scrub tank",
            "@weekly",
        ] {
            assert_eq!(Calendar::parse(cron), Err(Refused::Cron), "{cron}");
        }
        assert!(Calendar::parse("Sat *-*-* 03:00:00 UTC").is_ok());
    }

    fn read(text: &str) -> Result<Dates, Refused> {
        Dates::read(&Run::Success {
            stdout: text.into(),
            stderr: Vec::new(),
        })
    }

    // Printed by systemd 262 in Berlin and in UTC.
    const BERLIN: &str = "  Original form: Sat 03:00\n\
        Normalized form: Sat *-*-* 03:00:00\n\
        \x20   Next elapse: Sat 2027-01-02 03:00:00 CET\n\
        \x20      (in UTC): Sat 2027-01-02 02:00:00 UTC\n\
        \x20      From now: 5 days left\n\
        \x20  Iteration #2: Sat 2027-01-09 03:00:00 CET\n\
        \x20      (in UTC): Sat 2027-01-09 02:00:00 UTC\n\
        \x20      From now: 1 week 5 days left\n";
    const UTC: &str = "Normalized form: *-02-29 00:00:00\n\
        \x20   Next elapse: Tue 2028-02-29 00:00:00 UTC\n\
        \x20      From now: 1 year 2 months left\n";

    #[test]
    fn dates_are_shown_as_the_host_has_them_and_compared_in_utc() {
        let dates = read(BERLIN).unwrap();
        assert_eq!(dates.normal.as_str(), "Sat *-*-* 03:00:00");
        assert_eq!(dates.next[1].shown, "Sat 2027-01-09 03:00:00 CET");
        let at = |index: usize| rfc3339(UNIX_EPOCH + Duration::from_secs(dates.next[index].at));
        assert_eq!(
            [at(0), at(1)],
            ["2027-01-02T02:00:00Z", "2027-01-09T02:00:00Z"]
        );
        assert!(dates.closer_than(7 * 86_400 + 1) && !dates.closer_than(7 * 86_400));
        assert_eq!(dates.ends_after(), Some(2));
        let leap = read(UTC).unwrap().next.remove(0);
        let leap = rfc3339(UNIX_EPOCH + Duration::from_secs(leap.at));
        assert_eq!(leap, "2028-02-29T00:00:00Z");
    }

    #[test]
    fn what_never_comes_or_cannot_be_read_is_refused() {
        let never = "Normalized form: *-02-30 00:00:00\n    Next elapse: never\n";
        assert_eq!(read(never), Err(Refused::Never));
        let failed = |error| Dates::read(&Run::Error(error));
        assert_eq!(failed(ReadError::CommandFailed), Err(Refused::Unknown));
        assert_eq!(
            failed(ReadError::Unavailable),
            Err(Refused::Read(ReadError::Unavailable))
        );
        let no_utc = "Normalized form: daily\n    Next elapse: Sat 2027-01-02 03:00:00 CET\n";
        let strange = BERLIN.replace("Sat *-*-* 03:00:00", "%i");
        for text in ["", "Normalized form: daily\n", no_utc, &strange] {
            let unclear = Refused::Read(ReadError::InvalidOutput);
            assert_eq!(read(text), Err(unclear), "{text}");
        }
    }
}
