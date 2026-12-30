//! How a policy for snapshots gets onto the host: Zino's file for sanoid, and the service and timer
//! that run it (ADR 0032). `serve` and the helper build the same plan from their own readings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::policy::{self, KINDS, Policies, Policy, Retention};
use super::selftest::{FileState, UnitFile};
use super::{DAY, State as Ended, text, units};
use crate::dataset;
use crate::format::civil;
use crate::query::{Query, Run, Runner, SYSTEMCTL};
use crate::zpool::ReadError;

/// Zino's own file. The one of the operator lies a directory higher.
pub const CONFIG: &str = "/etc/sanoid/zino/sanoid.conf";
pub const TIMER: &str = "zino-snapshots.timer";
pub const SERVICE: &str = "zino-snapshots.service";

/// The service first, so that no timer is there without it.
pub static UNITS: [UnitFile; 2] = [
    UnitFile {
        name: SERVICE,
        path: "/etc/systemd/system/zino-snapshots.service",
        texts: &[include_str!("units/zino-snapshots.service")],
    },
    UnitFile {
        name: TIMER,
        path: "/etc/systemd/system/zino-snapshots.timer",
        texts: &[include_str!("units/zino-snapshots.timer")],
    },
];

/// The files that count here, as root or `serve` finds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    /// sanoid is installed.
    pub sanoid: bool,
    /// The text of [`CONFIG`], or `None` if there is no such file.
    pub config: Result<Option<String>, ReadError>,
    /// When it was written, in seconds.
    pub changed: Option<u64>,
    /// By name, those of [`UNITS`] that exist.
    pub units: BTreeMap<&'static str, Result<String, ReadError>>,
}

impl Host {
    pub fn empty() -> Self {
        Self {
            sanoid: false,
            config: Ok(None),
            changed: None,
            units: BTreeMap::new(),
        }
    }

    pub fn unread() -> Self {
        Self {
            config: Err(ReadError::Unavailable),
            ..Self::empty()
        }
    }
}

pub struct Readings {
    pub host: Host,
    /// The answer to [`Query::SnapshotUnits`].
    pub units: Run,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub sanoid: bool,
    /// `None` if somebody changed the file by hand.
    pub policies: Option<Policies>,
    pub timer: Timer,
    /// As in [`UNITS`].
    pub files: [FileState; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    pub enabled: bool,
    pub active: bool,
    /// systemd still shows a failed run. An ended schedule must not leave that behind.
    pub failed: bool,
    /// systemd has not read the files as they are, because a helper was killed in between.
    pub outdated: bool,
}

impl Timer {
    pub fn on(self) -> bool {
        self.enabled && self.active && !self.outdated
    }

    fn clean(self) -> bool {
        !self.enabled && !self.active && !self.failed && !self.outdated
    }
}

impl Readings {
    pub fn state(&self) -> Result<State, ReadError> {
        let config = self.host.config.as_ref().map_err(|error| *error)?;
        let shown = units(text(&self.units)?);
        let is = |unit: &str, key: &str, value: &str| {
            shown.get(unit).is_some_and(|unit| unit.get(key) == value)
        };
        let mut files = [FileState::Absent; 2];
        for (state, unit) in files.iter_mut().zip(&UNITS) {
            let found = self.host.units.get(unit.name);
            let found = found.map(|text| text.as_deref().map_err(|error| *error));
            *state = unit.state(found.transpose()?);
        }
        Ok(State {
            sanoid: self.host.sanoid,
            policies: match config {
                Some(text) => Policies::read(text),
                None => Some(Policies::default()),
            },
            timer: Timer {
                enabled: is(TIMER, "UnitFileState", "enabled"),
                active: is(TIMER, "ActiveState", "active"),
                failed: is(SERVICE, "ActiveState", "failed"),
                outdated: UNITS
                    .iter()
                    .any(|unit| is(unit.name, "NeedDaemonReload", "yes")),
            },
            files,
        })
    }

    /// Whether systemd has read the unit files that lie there.
    pub fn loaded(&self) -> bool {
        let Ok(shown) = text(&self.units).map(units) else {
            return false;
        };
        UNITS.iter().all(|file| {
            shown.get(file.name).is_some_and(|unit| {
                unit.get("LoadState") == "loaded"
                    && unit.get("FragmentPath") == file.path
                    && unit.get("NeedDaemonReload") == "no"
            })
        })
    }
}

/// One dataset gets a policy, another one, or none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotPlan {
    pub dataset: String,
    pub before: Option<Policy>,
    /// Without one the policy goes. Its snapshots stay.
    pub after: Option<Policy>,
    pub timer: Timer,
    /// As in [`UNITS`].
    pub files: [FileState; 2],
    /// Afterwards there is no policy at all.
    pub last: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    Unread(ReadError),
    /// sanoid is not installed.
    Missing,
    /// Somebody changed the file with the policies or a unit file by hand.
    Foreign,
    Policy(policy::Refused),
    Unchanged,
}

impl SnapshotPlan {
    pub fn inspect(state: &State, dataset: &str, after: Option<Policy>) -> Result<Self, Refused> {
        let mut policies = state.policies.clone().ok_or(Refused::Foreign)?;
        let before = policies.get(dataset).cloned();
        match &after {
            Some(policy) => {
                if !state.sanoid {
                    return Err(Refused::Missing);
                }
                if state.files.contains(&FileState::Foreign) {
                    return Err(Refused::Foreign);
                }
                let set = policies.set(dataset, policy.clone());
                set.map_err(Refused::Policy)?;
            }
            None => {
                policies.remove(dataset);
            }
        }
        let plan = Self {
            dataset: dataset.into(),
            before,
            after,
            timer: state.timer,
            files: state.files,
            last: policies.is_empty(),
        };
        let done = plan.before == plan.after && plan.writes().is_empty();
        match done && plan.switched(state.timer) {
            true => Err(Refused::Unchanged),
            false => Ok(plan),
        }
    }

    /// The policies with this change, as far as they are read again.
    pub fn policies(&self, now: &State) -> Option<Policies> {
        let mut policies = now.policies.clone()?;
        match &self.after {
            Some(policy) => policies.set(&self.dataset, policy.clone()).ok()?,
            None => drop(policies.remove(&self.dataset)),
        }
        Some(policies)
    }

    /// Which unit files change, by their place in [`UNITS`], and into what. One that somebody
    /// changed by hand stays.
    pub fn writes(&self) -> Vec<(usize, FileState)> {
        let files = self.files.iter().enumerate();
        let changed = files.filter_map(|(index, state)| match (self.last, state) {
            (false, FileState::Absent | FileState::Former(_)) => Some((index, FileState::Current)),
            (true, FileState::Current | FileState::Former(_)) => Some((index, FileState::Absent)),
            _ => None,
        });
        changed.collect()
    }

    /// Whether the timer is as this plan wants it.
    pub fn switched(&self, now: Timer) -> bool {
        match self.last {
            true => now.clean(),
            false => now.on(),
        }
    }

    /// Whether systemd has to read files again. A new unit counts too: a helper that was killed may
    /// have written it just before.
    pub fn reloads(&self) -> bool {
        !self.writes().is_empty() || self.timer.outdated || !self.last && !self.timer.on()
    }

    pub fn switch(on: bool) -> Vec<String> {
        let verb = if on { "enable" } else { "disable" };
        [verb, "--now", "--", TIMER].map(str::to_owned).to_vec()
    }

    pub fn forget() -> Vec<String> {
        ["reset-failed", "--", SERVICE].map(str::to_owned).to_vec()
    }

    /// The commands for the review, in their order.
    pub fn commands(&self) -> Vec<String> {
        let line = |args: Vec<String>| format!("{SYSTEMCTL} {}", args.join(" "));
        let reload = || line(vec!["daemon-reload".into()]);
        let mut commands = Vec::new();
        match self.last {
            true => {
                if self.timer.enabled || self.timer.active {
                    commands.push(line(Self::switch(false)));
                }
                if self.timer.failed {
                    commands.push(line(Self::forget()));
                }
                commands.extend(self.reloads().then(reload));
            }
            false => {
                commands.extend(self.reloads().then(reload));
                if !(self.timer.enabled && self.timer.active) {
                    commands.push(line(Self::switch(true)));
                }
            }
        }
        commands
    }
}

/// The query for [`Readings::units`].
pub const QUERY: Query = Query::SnapshotUnits;

const HOUR: u64 = 60 * 60;

/// When sanoid last wanted a snapshot of this kind, by the preferred times in its defaults: on the
/// hour, at 23:59, on Monday at 23:30, and on the first day of the month and of the year. In UTC.
fn due(kind: usize, now: u64) -> u64 {
    let every = |interval: u64, offset: u64| {
        let since = now.saturating_sub(offset);
        since - since % interval + offset
    };
    let month = |day: u64| day - (civil(day).2 as u64 - 1);
    match kind {
        0 => every(HOUR, 0),
        1 => every(DAY, DAY - 60),
        // The first day of 1970 was a Thursday.
        2 => every(7 * DAY, 4 * DAY + 23 * HOUR + 30 * 60),
        3 => month(now / DAY) * DAY,
        _ => {
            let mut first = month(now / DAY);
            while civil(first).1 != 1 {
                first = month(first - 1);
            }
            first * DAY
        }
    }
}

/// What the snapshots of a dataset, by name and time, say about its policy. sanoid itself reports
/// success even if a snapshot failed. `last` is the last run, `changed` the time of the policies.
pub(super) fn proven<'a>(
    keep: &Retention,
    snapshots: impl IntoIterator<Item = (&'a str, u64)>,
    changed: Option<u64>,
    last: Option<u64>,
    now: u64,
) -> Ended {
    let mut newest = [None; 5];
    for (name, created) in snapshots {
        if let Some(kind) = name.split_once('@').and_then(|(_, name)| kind(name)) {
            newest[kind] = newest[kind].max(Some(created));
        }
    }
    // The timer runs four times an hour, so by then one of its runs should have worked.
    let then = now.saturating_sub(HOUR);
    let counts = <[u32; 5]>::from(*keep);
    let wanted = (0..KINDS.len()).filter(|kind| counts[*kind] > 0);
    let late = wanted.map(|kind| (due(kind, then), newest[kind]));
    let oldest = late.filter(|(due, newest)| newest.is_none_or(|at| at < *due));
    match oldest.map(|(due, _)| due).min() {
        None => Ended::Succeeded,
        Some(_) if changed.is_some_and(|at| at > then) => Ended::Waiting,
        Some(due) if last.is_none_or(|last| last < due) => Ended::Late,
        Some(_) => Ended::Overdue,
    }
}

/// A snapshot that a policy covers by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// With its dataset.
    pub name: String,
    pub created: u64,
    /// The next run deletes it, unless a hold or a clone keeps it.
    pub doomed: bool,
    pub holds: u64,
    pub clones: Vec<String>,
}

impl Named {
    pub fn kept(&self) -> bool {
        self.holds > 0 || !self.clones.is_empty()
    }
}

/// Every snapshot of `name`, or of everything below it as well, that counts for sanoid.
pub async fn existing(
    runner: &impl Runner,
    name: &str,
    recursive: bool,
    keep: &Retention,
    now: u64,
) -> Result<Vec<Named>, ReadError> {
    let list = match recursive {
        true => Query::SnapshotTree(name.into()),
        false => Query::Snapshots(name.into()),
    };
    let state = Query::SnapshotState {
        anchor: name.into(),
        recursive,
    };
    let (list, state) = futures_util::future::join(runner.run(list), runner.run(state)).await;
    let times = dataset::snapshot_times(list.capture(), name, recursive)?;
    let mut state = dataset::snapshot_state(state.capture(), name, recursive)?;
    let times = times.iter().map(|(name, at)| (name.as_str(), *at));
    let mut covered = covered(times, keep, now);
    for snapshot in &mut covered {
        // One that came or went in between has nothing that keeps it.
        if let Some(state) = state.remove(&snapshot.name) {
            (snapshot.holds, snapshot.clones) = (state.deps.holds, state.deps.clones);
        }
    }
    Ok(covered)
}

/// The kind that sanoid reads from the name of a snapshot, whoever made it.
fn kind(snapshot: &str) -> Option<usize> {
    let kind = snapshot.strip_prefix("autosnap")?.rsplit_once('_')?.1;
    KINDS.iter().position(|(_, name, ..)| *name == kind)
}

/// Every snapshot that counts for sanoid, oldest first, from full names and times. sanoid deletes
/// one that is older than the policy reaches, as long as more of its kind are left than wanted.
pub fn covered<'a>(
    snapshots: impl IntoIterator<Item = (&'a str, u64)>,
    keep: &Retention,
    now: u64,
) -> Vec<Named> {
    let mut groups: BTreeMap<(&str, usize), Vec<(u64, &str)>> = BTreeMap::new();
    for (name, created) in snapshots {
        if let Some((dataset, snapshot)) = name.split_once('@')
            && let Some(kind) = kind(snapshot)
        {
            groups
                .entry((dataset, kind))
                .or_default()
                .push((created, name));
        }
    }
    let counts = <[u32; 5]>::from(*keep);
    let mut covered = Vec::new();
    for ((_, kind), mut group) in groups {
        group.sort_unstable();
        let (count, seconds) = (u64::from(counts[kind]), KINDS[kind].4);
        let oldest = now.saturating_sub(count * seconds);
        let mut left = group.len() as u64;
        for (created, name) in group {
            let doomed = created < oldest && left > count;
            left -= u64::from(doomed);
            covered.push(Named {
                name: name.into(),
                created,
                doomed,
                holds: 0,
                clones: Vec::new(),
            });
        }
    }
    covered.sort_by(|a, b| (a.created, &a.name).cmp(&(b.created, &b.name)));
    covered
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::DAY;

    const ON: &str = "Id=zino-snapshots.timer\nLoadState=loaded\nActiveState=active\n\
        UnitFileState=enabled\nNeedDaemonReload=no\n\
        FragmentPath=/etc/systemd/system/zino-snapshots.timer\n\n\
        Id=zino-snapshots.service\nLoadState=loaded\nActiveState=inactive\nNeedDaemonReload=no\n\
        FragmentPath=/etc/systemd/system/zino-snapshots.service\n";
    const OFF: &str = "Id=zino-snapshots.timer\nLoadState=not-found\nActiveState=inactive\n\n\
        Id=zino-snapshots.service\nLoadState=not-found\nActiveState=inactive\n";

    fn policy(text: &str) -> Policy {
        Policy {
            guid: 17,
            recursive: true,
            keep: text.parse().unwrap(),
        }
    }

    fn readings(shown: &str, policies: &[(&str, Policy)]) -> Readings {
        let mut all = Policies::default();
        for (name, policy) in policies {
            all.set(name, policy.clone()).unwrap();
        }
        let there = !policies.is_empty();
        let files = UNITS.iter().filter(|_| there);
        Readings {
            host: Host {
                sanoid: true,
                config: Ok(there.then(|| all.text())),
                changed: None,
                units: files
                    .map(|unit| (unit.name, Ok(unit.texts[0].to_owned())))
                    .collect(),
            },
            units: Run::Success {
                stdout: shown.as_bytes().to_vec(),
                stderr: Vec::new(),
            },
        }
    }

    fn plan(
        readings: &Readings,
        name: &str,
        after: Option<Policy>,
    ) -> Result<SnapshotPlan, Refused> {
        SnapshotPlan::inspect(&readings.state().unwrap(), name, after)
    }

    #[test]
    fn the_first_policy_brings_the_timer_and_the_last_one_takes_it_along() {
        let none = readings(OFF, &[]);
        let first = plan(&none, "tank", Some(policy("7d"))).unwrap();
        assert!(!first.last);
        assert_eq!(
            first.writes(),
            [(0, FileState::Current), (1, FileState::Current)]
        );
        assert_eq!(
            first.commands(),
            [
                format!("{SYSTEMCTL} daemon-reload"),
                format!("{SYSTEMCTL} enable --now -- zino-snapshots.timer"),
            ]
        );
        assert_eq!(plan(&none, "tank", None), Err(Refused::Unchanged));

        let one = readings(ON, &[("tank", policy("7d"))]);
        assert!(one.loaded() && !none.loaded());
        assert_eq!(
            plan(&one, "tank", Some(policy("7d"))),
            Err(Refused::Unchanged)
        );
        let other = plan(&one, "tank", Some(policy("3d"))).unwrap();
        assert!(other.writes().is_empty() && other.commands().is_empty());
        let last = plan(&one, "tank", None).unwrap();
        assert!(last.last);
        assert_eq!(
            last.writes(),
            [(0, FileState::Absent), (1, FileState::Absent)]
        );
        assert_eq!(
            last.commands(),
            [
                format!("{SYSTEMCTL} disable --now -- zino-snapshots.timer"),
                format!("{SYSTEMCTL} daemon-reload"),
            ]
        );

        let two = readings(ON, &[("tank", policy("7d")), ("backup", policy("1w"))]);
        let removed = plan(&two, "tank", None).unwrap();
        assert!(!removed.last && removed.writes().is_empty() && removed.commands().is_empty());
        let rest = removed.policies(&two.state().unwrap()).unwrap();
        assert_eq!(
            rest.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            ["backup"]
        );
    }

    #[test]
    fn what_a_killed_helper_left_can_be_finished() {
        // The file is there, the timer is not on.
        let half = readings(OFF, &[("tank", policy("7d"))]);
        let rest = plan(&half, "tank", Some(policy("7d"))).unwrap();
        assert_eq!(rest.commands().len(), 2);
        // The last policy is gone, the units and a failed run are not.
        let mut left = readings(
            &ON.replace("ActiveState=inactive", "ActiveState=failed"),
            &[],
        );
        left.host.units = readings(ON, &[("tank", policy("7d"))]).host.units;
        let rest = plan(&left, "tank", None).unwrap();
        assert_eq!(rest.commands().len(), 3);
        assert_eq!(rest.writes().len(), 2);
    }

    #[test]
    fn files_changed_by_hand_stay() {
        let mut by_hand = readings(ON, &[("tank", policy("7d"))]);
        by_hand.host.units.insert(SERVICE, Ok("[Service]\n".into()));
        assert_eq!(
            plan(&by_hand, "tank", Some(policy("3d"))),
            Err(Refused::Foreign)
        );
        // It still ends, and only Zino's own file goes.
        let last = plan(&by_hand, "tank", None).unwrap();
        assert_eq!(last.writes(), [(1, FileState::Absent)]);

        by_hand.host.config = Ok(Some("[tank]\ndaily = 1\n".into()));
        assert_eq!(plan(&by_hand, "tank", None), Err(Refused::Foreign));
        by_hand.host.config = Err(ReadError::Unavailable);
        assert!(by_hand.state().is_err());
    }

    #[test]
    fn without_sanoid_a_policy_can_only_go() {
        let mut gone = readings(ON, &[("tank", policy("7d"))]);
        gone.host.sanoid = false;
        assert_eq!(
            plan(&gone, "tank", Some(policy("3d"))),
            Err(Refused::Missing)
        );
        assert!(plan(&gone, "tank", None).is_ok());
    }

    #[test]
    fn a_policy_that_the_file_cannot_hold_is_refused() {
        let one = readings(ON, &[("tank/a", policy("7d"))]);
        let refused = |name: &str| plan(&one, name, Some(policy("1d")));
        assert_eq!(
            refused("tank/a b"),
            Err(Refused::Policy(policy::Refused::Name))
        );
        let overlap = policy::Refused::Overlap("tank/a".into());
        assert_eq!(refused("tank/a/b"), Err(Refused::Policy(overlap)));
    }

    #[test]
    fn each_kind_is_due_when_sanoid_wants_it() {
        // Thu 2026-12-31 12:34:56 UTC
        let now = 1_798_720_496;
        let at = |kind| {
            crate::format::rfc3339(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(due(kind, now)),
            )
        };
        assert_eq!(at(0), "2026-12-31T12:00:00Z");
        assert_eq!(at(1), "2026-12-30T23:59:00Z");
        assert_eq!(at(2), "2026-12-28T23:30:00Z");
        assert_eq!(at(3), "2026-12-01T00:00:00Z");
        assert_eq!(at(4), "2026-01-01T00:00:00Z");
        // Exactly then it is due.
        for kind in 0..KINDS.len() {
            assert_eq!(due(kind, due(kind, now)), due(kind, now), "{kind}");
            assert!(due(kind, due(kind, now) - 1) < due(kind, now), "{kind}");
        }
    }

    #[test]
    fn only_a_young_snapshot_of_each_kind_proves_a_policy() {
        // Ten minutes past an hour, long after the policy was set.
        let now = 20_000 * DAY + 5 * HOUR + 600;
        let keep = "24h 7d".parse().unwrap();
        let hourly = |ago: u64| ("tank@autosnap_a_hourly", now - ago);
        let daily = |ago: u64| ("tank@autosnap_a_daily", now - ago);
        let state = |snapshots: &[(&str, u64)], changed: u64, last: u64| {
            let snapshots = snapshots.iter().copied();
            proven(&keep, snapshots, Some(now - changed), Some(now - last), now)
        };
        let old = 9 * DAY;
        let good = [hourly(600), daily(5 * HOUR)];
        assert_eq!(state(&good, old, 60), Ended::Succeeded);
        // The last hourly one is missing for ten minutes, then for more than an hour.
        assert_eq!(
            state(&[hourly(HOUR + 600), daily(5 * HOUR)], old, 60),
            Ended::Succeeded
        );
        let gap = [hourly(2 * HOUR + 600), daily(5 * HOUR)];
        assert_eq!(state(&gap, old, 60), Ended::Overdue);
        assert_eq!(state(&[hourly(600)], old, 60), Ended::Overdue);
        // The host was off, or the policy is new.
        assert_eq!(state(&gap, old, 9 * HOUR), Ended::Late);
        assert_eq!(proven(&keep, gap, Some(1), None, now), Ended::Late);
        assert_eq!(state(&[], HOUR - 1, 60), Ended::Waiting);
        assert_eq!(state(&[], HOUR, 60), Ended::Overdue);
        // Other names prove nothing.
        assert_eq!(
            state(&[("tank@daily", now), hourly(0)], old, 60),
            Ended::Overdue
        );
    }

    #[test]
    fn old_snapshots_go_only_while_enough_are_left() {
        let now = 1000 * DAY;
        let name = |day: u64| format!("tank@autosnap_{day}_daily");
        let days = |ages: &[u64]| -> Vec<_> {
            ages.iter()
                .map(|age| (name(*age), now - age * DAY - 1))
                .collect()
        };
        let doomed = |ages: &[u64], keep: &str| -> Vec<String> {
            let all = days(ages);
            let all = all.iter().map(|(name, at)| (name.as_str(), *at));
            let covered = covered(all, &keep.parse().unwrap(), now);
            assert_eq!(covered.len(), ages.len());
            covered
                .into_iter()
                .filter(|s| s.doomed)
                .map(|s| s.name)
                .collect()
        };
        assert_eq!(doomed(&[0, 1, 2, 3], "3d"), [name(3)]);
        // Old ones stay if the host was off and there are no newer ones.
        assert!(doomed(&[50, 60, 70], "3d").is_empty());
        assert_eq!(doomed(&[50, 60, 70, 80], "3d"), [name(80)]);
        // More than wanted, but none is old enough.
        assert!(doomed(&[0, 0, 0, 0], "3d").is_empty());
        // A kind that is not named goes completely.
        assert_eq!(doomed(&[0, 5], "4h"), [name(5), name(0)]);
    }

    #[test]
    fn only_names_like_those_of_sanoid_count_and_each_dataset_by_itself() {
        let now = 1000 * DAY;
        let names = [
            "tank@autosnap_2026-01-01_00:00:00_daily",
            "tank@autosnap_by-hand_daily",
            "tank/a@autosnap_2026-01-01_00:00:00_daily",
            "tank@backup_daily",
            "tank@by-hand",
            "tank@autosnap_daily_old",
            "tank@zfs-auto-snap_daily-2026",
            "tank@autosnap_2026-01-01_00:00:00_frequently",
        ];
        let all = names.iter().zip(1..).map(|(name, at)| (*name, at));
        let covered = covered(all, &"1d".parse().unwrap(), now);
        let brief: Vec<_> = covered
            .iter()
            .map(|s| (s.name.as_str(), s.doomed))
            .collect();
        assert_eq!(
            brief,
            [(names[0], true), (names[1], false), (names[2], false)]
        );
    }
}
