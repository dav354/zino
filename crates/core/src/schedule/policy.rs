//! Zino's own policies for snapshots, and the file that sanoid reads them from (ADR 0032).

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::DAY;
use crate::change::in_subtree;

/// The letter, sanoid's setting, one and many of them, and the seconds that one covers for sanoid.
pub(super) type Kind = (char, &'static str, &'static str, &'static str, u64);

pub(super) const KINDS: [Kind; 5] = [
    ('h', "hourly", "hour", "hours", 60 * 60),
    ('d', "daily", "day", "days", DAY),
    ('w', "weekly", "week", "weeks", 7 * DAY),
    ('m', "monthly", "month", "months", 31 * DAY),
    ('y', "yearly", "year", "years", 365 * DAY + DAY / 4),
];
const MOST: u32 = 1000;
const ORIGIN: &str = "# Written by Zino. It does not touch this file after a change by hand.\n";

/// How many snapshots of each kind stay, in the order of [`KINDS`]. At least one kind has some.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "[u32; 5]", into = "[u32; 5]")]
pub struct Retention([u32; 5]);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BadRetention {
    /// Nothing would be kept.
    Empty,
    /// This part is no count with one of the letters.
    Unclear(String),
    /// This kind has two counts.
    Twice(&'static str),
    /// This part has a count above [`MOST`].
    TooMany(String),
}

impl fmt::Display for BadRetention {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Keep at least one snapshot, for example 24h 30d 12m."),
            Self::Unclear(part) => write!(
                f,
                "“{part}” is not clear. Write a count and h, d, w, m or y, for example 24h 30d 12m."
            ),
            Self::Twice(kind) => write!(f, "There are two counts for {kind} snapshots."),
            Self::TooMany(part) => write!(f, "“{part}” is more than {MOST}."),
        }
    }
}

impl TryFrom<[u32; 5]> for Retention {
    type Error = BadRetention;

    fn try_from(counts: [u32; 5]) -> Result<Self, BadRetention> {
        if let Some(count) = counts.iter().find(|count| **count > MOST) {
            return Err(BadRetention::TooMany(count.to_string()));
        }
        match counts == [0; 5] {
            true => Err(BadRetention::Empty),
            false => Ok(Self(counts)),
        }
    }
}

impl From<Retention> for [u32; 5] {
    fn from(retention: Retention) -> Self {
        retention.0
    }
}

impl FromStr for Retention {
    type Err = BadRetention;

    /// `24h 30d 12m`, in any order.
    fn from_str(text: &str) -> Result<Self, BadRetention> {
        let mut counts = [None; 5];
        for part in text.split_ascii_whitespace() {
            let unclear = || BadRetention::Unclear(part.into());
            let letter = part.chars().next_back().ok_or_else(unclear)?;
            let kind = KINDS.iter().position(|(known, ..)| *known == letter);
            let kind = kind.ok_or_else(unclear)?;
            let digits = &part[..part.len() - letter.len_utf8()];
            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(unclear());
            }
            // Only a number that is too large for the type fails here.
            let count = digits.parse().unwrap_or(u32::MAX);
            if count > MOST {
                return Err(BadRetention::TooMany(part.into()));
            }
            if counts[kind].replace(count).is_some() {
                return Err(BadRetention::Twice(KINDS[kind].1));
            }
        }
        counts.map(Option::unwrap_or_default).try_into()
    }
}

/// The text that [`Retention::from_str`] reads.
impl fmt::Display for Retention {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts = self
            .kept()
            .map(|(count, (letter, ..))| format!("{count}{letter}"));
        f.write_str(&parts.collect::<Vec<_>>().join(" "))
    }
}

impl Retention {
    fn kept(&self) -> impl Iterator<Item = (u32, &'static Kind)> {
        self.0
            .into_iter()
            .zip(&KINDS)
            .filter(|(count, _)| *count > 0)
    }

    /// `24 hourly, 30 daily and 12 monthly`
    pub fn words(&self) -> String {
        let mut parts: Vec<_> = self
            .kept()
            .map(|(count, (_, name, ..))| format!("{count} {name}"))
            .collect();
        let last = parts.pop().unwrap_or_default();
        match parts.is_empty() {
            true => last,
            false => format!("{} and {last}", parts.join(", ")),
        }
    }

    /// How far back the oldest snapshot reaches once enough were taken, such as `12 months`.
    pub fn reach(&self) -> String {
        let oldest = self
            .kept()
            .max_by_key(|(count, (.., seconds))| u64::from(*count) * seconds);
        oldest.map_or_else(String::new, |(count, (_, _, one, many, _))| {
            format!("{count} {}", if count == 1 { one } else { many })
        })
    }

    /// The snapshots of one dataset once enough were taken.
    pub fn total(&self) -> u32 {
        self.0.iter().sum()
    }

    /// The kinds that `after` keeps fewer of, which deletes snapshots.
    pub fn lowered(&self, after: &Self) -> Vec<&'static str> {
        let kinds = self.0.iter().zip(after.0).zip(KINDS);
        let lowered = kinds.filter(|((before, after), _)| after < *before);
        lowered.map(|(_, (_, name, ..))| name).collect()
    }
}

/// sanoid gets this name right everywhere.
///
/// For the children it puts the name into a shell command without quotes, so a space would leave
/// their snapshots for ever, and it passes over each section that begins with `template`.
pub fn valid_dataset(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"_-.:/".contains(&byte);
    name.starts_with(|first: char| first.is_ascii_alphabetic())
        && !name.starts_with("template")
        && name.bytes().all(allowed)
        && name.split('/').all(|part| !part.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// Tells another dataset that later has the same name.
    pub guid: u64,
    /// With everything below it.
    pub recursive: bool,
    pub keep: Retention,
}

/// The whole file, by dataset. No policy covers the dataset of another one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Policies(BTreeMap<String, Policy>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// sanoid does not get this name right.
    Name,
    /// The policy of this dataset covers the same snapshots.
    Overlap(String),
}

impl Policies {
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Policy)> {
        self.0
            .iter()
            .map(|(dataset, policy)| (dataset.as_str(), policy))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, dataset: &str) -> Option<&Policy> {
        self.0.get(dataset)
    }

    /// The policy that covers this dataset, its own or one above it.
    pub fn covering(&self, dataset: &str) -> Option<(&str, &Policy)> {
        self.iter().find(|(name, policy)| {
            *name == dataset || (policy.recursive && in_subtree(dataset, name))
        })
    }

    /// Add a policy or replace the one of the same dataset.
    pub fn set(&mut self, dataset: &str, policy: Policy) -> Result<(), Refused> {
        if !valid_dataset(dataset) {
            return Err(Refused::Name);
        }
        let other = self.iter().find(|(name, other)| {
            *name != dataset
                && (other.recursive && in_subtree(dataset, name)
                    || policy.recursive && in_subtree(name, dataset))
        });
        if let Some((name, _)) = other {
            return Err(Refused::Overlap(name.into()));
        }
        self.0.insert(dataset.into(), policy);
        Ok(())
    }

    pub fn remove(&mut self, dataset: &str) -> Option<Policy> {
        self.0.remove(dataset)
    }

    /// The file for sanoid, with every count spelled out: its defaults keep more than nothing.
    pub fn text(&self) -> String {
        let mut text = String::from(ORIGIN);
        for (dataset, policy) in &self.0 {
            let recursive = if policy.recursive { "zfs" } else { "no" };
            let _ = write!(
                text,
                "\n# GUID {}\n[{dataset}]\nrecursive = {recursive}\nautosnap = yes\n\
                 autoprune = yes\nfrequently = 0\n",
                policy.guid
            );
            for (count, (_, name, ..)) in policy.keep.0.iter().zip(KINDS) {
                let _ = writeln!(text, "{name} = {count}");
            }
        }
        text
    }

    /// `None` if the file is not exactly what Zino would write for some policies.
    pub fn read(text: &str) -> Option<Self> {
        let mut policies = Self::default();
        for section in text.strip_prefix(ORIGIN)?.split("\n# GUID ").skip(1) {
            let (guid, rest) = section.split_once('\n')?;
            let (dataset, rest) = rest.strip_prefix('[')?.split_once("]\n")?;
            let values = rest.lines().map(|line| line.split_once(" = "));
            let values: BTreeMap<_, _> = values.collect::<Option<_>>()?;
            let mut counts = [0; 5];
            for (count, (_, name, ..)) in counts.iter_mut().zip(KINDS) {
                *count = values.get(name)?.parse().ok()?;
            }
            let policy = Policy {
                guid: guid.parse().ok()?,
                recursive: *values.get("recursive")? == "zfs",
                keep: counts.try_into().ok()?,
            };
            policies.set(dataset, policy).ok()?;
        }
        // Everything that was not looked at above shows here.
        (policies.text() == text).then_some(policies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keep(text: &str) -> Retention {
        text.parse().unwrap()
    }

    fn policy(recursive: bool, text: &str) -> Policy {
        Policy {
            guid: 17,
            recursive,
            keep: keep(text),
        }
    }

    #[test]
    fn a_text_gives_the_counts_and_comes_back() {
        assert_eq!(<[u32; 5]>::from(keep("24h 30d 12m")), [24, 30, 0, 12, 0]);
        assert_eq!(
            keep("  2y 12m\t4w 1d 1000h ").to_string(),
            "1000h 1d 4w 12m 2y"
        );
        assert_eq!(keep("0h 7d").to_string(), "7d");
        assert_eq!(
            keep("24h 30d 12m").words(),
            "24 hourly, 30 daily and 12 monthly"
        );
        assert_eq!(keep("7d").words(), "7 daily");
        assert_eq!(keep("24h 30d 12m").total(), 66);
    }

    #[test]
    fn the_reach_is_the_oldest_snapshot_and_not_the_last_kind() {
        for (text, reach) in [
            ("24h 30d 12m", "12 months"),
            ("1000h 3d", "1000 hours"),
            ("90d 1m", "90 days"),
            ("1w", "1 week"),
            ("23m 2y", "2 years"),
            ("24m 2y", "24 months"),
        ] {
            assert_eq!(keep(text).reach(), reach, "{text}");
        }
    }

    #[test]
    fn an_unclear_text_names_the_part() {
        let unclear = |part: &str| BadRetention::Unclear(part.into());
        for (text, error) in [
            ("", BadRetention::Empty),
            ("0h 0d", BadRetention::Empty),
            ("24h 30", unclear("30")),
            ("h", unclear("h")),
            ("24H", unclear("24H")),
            ("-1d", unclear("-1d")),
            ("+1d", unclear("+1d")),
            ("1.5d", unclear("1.5d")),
            ("15min", unclear("15min")),
            ("3ü", unclear("3ü")),
            ("24 h", unclear("24")),
            ("24h,30d", unclear("24h,30d")),
            ("1d 2d", BadRetention::Twice("daily")),
            ("0d 2d", BadRetention::Twice("daily")),
            ("1001h", BadRetention::TooMany("1001h".into())),
            ("99999999999d", BadRetention::TooMany("99999999999d".into())),
        ] {
            assert_eq!(text.parse::<Retention>(), Err(error), "{text}");
        }
    }

    #[test]
    fn a_message_cannot_hold_other_counts_than_the_form() {
        let read = |json: &str| serde_json::from_str::<Retention>(json);
        assert_eq!(read("[24,30,0,12,0]").unwrap(), keep("24h 30d 12m"));
        for json in ["[0,0,0,0,0]", "[1001,0,0,0,0]", "[1,1,1,1]", "[-1,1,0,0,0]"] {
            assert!(read(json).is_err(), "{json}");
        }
    }

    #[test]
    fn only_fewer_snapshots_of_a_kind_count_as_lowered() {
        let before = keep("24h 30d 3m");
        assert_eq!(before.lowered(&keep("24h 7d 1w")), ["daily", "monthly"]);
        assert!(before.lowered(&keep("48h 30d 3m 1y")).is_empty());
    }

    #[test]
    fn names_that_sanoid_gets_wrong_are_refused() {
        for name in [
            "tank",
            "tank/media",
            "tank/a-b_c.d:e",
            "tank/template_x",
            "a/1",
        ] {
            assert!(valid_dataset(name), "{name}");
        }
        for name in [
            "",
            "tank/my data",
            "tank;reboot",
            "tank/$(id)",
            "tank/`id`",
            "tank]",
            "tank\nx",
            "tank/",
            "/tank",
            "tank//a",
            "tank@a",
            "template_a",
            "templates/a",
            "1tank",
            "tänk",
        ] {
            assert!(!valid_dataset(name), "{name:?}");
        }
    }

    #[test]
    fn two_policies_never_cover_one_dataset() {
        let mut policies = Policies::default();
        policies.set("tank/a", policy(true, "7d")).unwrap();
        let below = policies.set("tank/a/b", policy(false, "1d"));
        assert_eq!(below, Err(Refused::Overlap("tank/a".into())));
        let above = policies.set("tank", policy(true, "1d"));
        assert_eq!(above, Err(Refused::Overlap("tank/a".into())));
        // Without what is below it, or beside it, both can stay.
        policies.set("tank", policy(false, "1d")).unwrap();
        policies.set("tank/ab", policy(true, "1d")).unwrap();
        policies.set("tank/a", policy(false, "3d")).unwrap();
        assert_eq!(
            policies.set("tank/a b", policy(false, "1d")),
            Err(Refused::Name)
        );

        assert_eq!(policies.covering("tank/ab/c").unwrap().0, "tank/ab");
        assert_eq!(policies.covering("tank/a").unwrap().1.keep, keep("3d"));
        assert_eq!(policies.covering("tank/a/b"), None);
        assert_eq!(policies.remove("tank/a").unwrap().keep, keep("3d"));
        assert_eq!(policies.get("tank/a"), None);
    }

    #[test]
    fn only_a_file_exactly_as_written_is_zinos() {
        let mut policies = Policies::default();
        assert_eq!(Policies::read(&policies.text()), Some(policies.clone()));
        policies
            .set("tank/media", policy(true, "24h 30d 12m"))
            .unwrap();
        policies.set("backup", policy(false, "1w 2y")).unwrap();
        let text = policies.text();
        assert_eq!(Policies::read(&text), Some(policies));
        for changed in [
            text.replace("daily = 30", "daily = 31 "),
            text.replace("daily = 30", "daily = 030"),
            text.replace("frequently = 0", "frequently = 4"),
            text.replace("recursive = no", "recursive = yes"),
            text.replace("autoprune = yes\n", ""),
            text.replace("[backup]", "[template_x]"),
            text.replace("# GUID 17\n", ""),
            text.replace("# Written by Zino.", "# Mine."),
            format!("{text}pruning_script = /bin/x\n"),
            format!("{text}\n[tank]\ndaily = 1\n"),
            format!("{text}{}", text.strip_prefix(ORIGIN).unwrap()),
            text.replace('\n', "\r\n"),
            String::new(),
        ] {
            assert_eq!(Policies::read(&changed), None, "{changed}");
        }
    }

    /// What sanoid makes of the file, by the reading of other people's files.
    #[test]
    fn sanoid_keeps_what_the_policy_says() {
        let mut policies = Policies::default();
        policies
            .set("tank/media", policy(true, "24h 30d 12m"))
            .unwrap();
        policies.set("backup", policy(false, "1w")).unwrap();
        let defaults = "[template_default]\npath =\nrecursive =\nuse_template =\nautoprune = yes\n\
            frequently = 0\nhourly = 48\ndaily = 90\nweekly = 0\nmonthly = 6\nyearly = 0\n\
            autosnap = yes\n";
        let read = super::super::sanoid::policies(&policies.text(), Some(defaults));
        let read: Vec<_> = read
            .iter()
            .map(|p| {
                (
                    p.dataset.as_str(),
                    p.recursive,
                    p.rule.as_ref().unwrap().describe(),
                )
            })
            .collect();
        assert_eq!(
            read,
            [
                ("backup", Some(false), "keeps 1 weekly".into()),
                (
                    "tank/media",
                    Some(true),
                    "keeps 24 hourly, 30 daily, 12 monthly".into()
                ),
            ]
        );
    }
}
