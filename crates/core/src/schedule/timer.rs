//! The timer of OpenZFS for the scrub or TRIM of one pool, and its way from Debian's cron job and
//! back (ADR 0006). `serve` and the helper build the same plan from their own readings.

use serde::{Deserialize, Serialize};

use super::{CRON, Files, PERIODIC_SCRUB, PERIODIC_TRIM, Unit, cron, properties, text, units};
use crate::maintenance::valid_pool_name;
use crate::query::{Query, Run, Runner, SYSTEMCTL, ZFS};
use crate::task;
use crate::zpool::ReadError;

const DAY: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    Scrub,
    Trim,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Interval {
    Weekly,
    Monthly,
}

pub const INTERVALS: [Interval; 2] = [Interval::Weekly, Interval::Monthly];

impl Interval {
    pub fn name(self) -> &'static str {
        match self {
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }

    fn other(self) -> Self {
        match self {
            Self::Weekly => Self::Monthly,
            Self::Monthly => Self::Weekly,
        }
    }

    /// No date can lie further apart.
    fn longest(self) -> u64 {
        match self {
            Self::Weekly => 7 * DAY,
            Self::Monthly => 31 * DAY,
        }
    }
}

impl Job {
    /// The property of Debian's cron job.
    pub fn property(self) -> &'static str {
        match self {
            Self::Scrub => PERIODIC_SCRUB,
            Self::Trim => PERIODIC_TRIM,
        }
    }

    fn script(self) -> &'static str {
        match self {
            Self::Scrub => "/usr/lib/zfs-linux/scrub",
            Self::Trim => "/usr/lib/zfs-linux/trim",
        }
    }

    pub fn timer(self, interval: Interval, pool: &str) -> String {
        let work = match self {
            Self::Scrub => "scrub",
            Self::Trim => "trim",
        };
        format!("zfs-{work}-{}@{pool}.timer", interval.name())
    }
}

/// Whether systemd can start a timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Load {
    Loaded,
    Masked,
    /// The template is not there or cannot be read.
    Missing,
}

/// One timer of a pool as systemd reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    /// It starts with the host.
    pub enabled: bool,
    pub active: bool,
    pub load: Load,
    /// `weekly` or `monthly` as packaged, else what someone else set.
    pub when: String,
    /// Files of the host that replace or change the packaged unit.
    pub files: Vec<String>,
}

impl Timer {
    fn new(unit: &Unit<'_>) -> Self {
        let file = Some(unit.get("FragmentPath")).filter(|path| !path.is_empty());
        let packaged = |path: &&str| {
            ["/usr/lib/systemd/system/", "/lib/systemd/system/"]
                .iter()
                .any(|directory| path.starts_with(directory))
        };
        let changed = file.into_iter().filter(|path| !packaged(path));
        let drop_ins = unit.get("DropInPaths").split_whitespace();
        Self {
            enabled: unit.get("UnitFileState") == "enabled",
            active: unit.active(),
            load: match unit.get("LoadState") {
                "loaded" => Load::Loaded,
                "masked" => Load::Masked,
                _ => Load::Missing,
            },
            when: unit.when(),
            files: changed.chain(drop_ins).map(str::to_owned).collect(),
        }
    }

    fn on(&self) -> bool {
        self.enabled && self.active
    }

    pub fn off(&self) -> bool {
        !self.enabled && !self.active
    }

    /// It runs as OpenZFS ships it.
    pub fn packaged(&self, interval: Interval) -> bool {
        self.files.is_empty() && self.when == interval.name()
    }
}

/// Whether the cron job of Debian works on a pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByCron {
    No,
    /// It trims a pool without a value only if every disk is NVMe.
    OnlyNvme,
    Yes,
}

/// What the host says about one kind of work on one pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Found {
    /// A string, like every GUID in the API; `None` if the pool is not imported.
    pub guid: Option<String>,
    pub weekly: Timer,
    pub monthly: Timer,
    /// The value of Debian's property on the pool, if it has one.
    pub property: Option<String>,
    /// When Debian's cron job does this work, if its file has one. Cron may be stopped.
    pub cron: Option<String>,
    pub cron_runs: bool,
}

impl Found {
    pub fn timer(&self, interval: Interval) -> &Timer {
        match interval {
            Interval::Weekly => &self.weekly,
            Interval::Monthly => &self.monthly,
        }
    }

    fn timed(&self) -> bool {
        !(self.weekly.off() && self.monthly.off())
    }

    /// What the cron job does with the pool whenever cron runs.
    pub fn by_cron(&self, job: Job) -> ByCron {
        if self.guid.is_none() || self.cron.is_none() {
            return ByCron::No;
        }
        // The scripts take no other values.
        match (self.property.as_deref(), job) {
            (Some("enable"), _) | (None | Some("auto"), Job::Scrub) => ByCron::Yes,
            (None | Some("auto"), Job::Trim) => ByCron::OnlyNvme,
            _ => ByCron::No,
        }
    }

    /// The pool can go to cron. A stopped one would do nothing.
    pub fn can_return(&self, job: Job) -> bool {
        let there = self.guid.is_some() && self.cron.is_some() && self.cron_runs;
        there && self.by_cron(job) != ByCron::Yes
    }

    /// The choice that describes the pool as it is, if one does.
    pub fn current(&self, job: Job) -> Option<Wanted> {
        let timers = [&self.weekly, &self.monthly];
        match (self.by_cron(job), self.cron_runs) {
            (ByCron::No, _) if timers[0].on() && timers[1].off() => {
                Some(Wanted::Every(Interval::Weekly))
            }
            (ByCron::No, _) if timers[0].off() && timers[1].on() => {
                Some(Wanted::Every(Interval::Monthly))
            }
            (ByCron::No, _) if !self.timed() => Some(Wanted::Off),
            (ByCron::Yes, true) if !self.timed() => Some(Wanted::Cron),
            _ => None,
        }
    }
}

/// What a plan is built from.
pub struct Readings {
    pub status: Run,
    pub timers: Run,
    pub properties: Run,
    pub files: Files,
}

/// The timers of a pool, or a refusal of its name before anything uses it.
pub fn query(pool: &str) -> Result<Query, Refused> {
    if !valid_pool_name(pool) {
        return Err(Refused::Name);
    }
    let names = |job: Job| INTERVALS.map(|interval| job.timer(interval, pool));
    let ([a, b], [c, d]) = (names(Job::Scrub), names(Job::Trim));
    Ok(Query::PoolTimers([a, b, c, d]))
}

impl Readings {
    pub async fn read(runner: &impl Runner, pool: &str) -> Result<Self, Refused> {
        let (status, timers, properties, files) = futures_util::future::join4(
            runner.run(Query::TaskStatus),
            runner.run(query(pool)?),
            runner.run(Query::ScheduleProperties),
            runner.schedule_files(),
        )
        .await;
        Ok(Self {
            status,
            timers,
            properties,
            files,
        })
    }

    /// What a form shows about a pool. A timer of one that is not imported can go off.
    pub fn about(&self, job: Job, pool: &str) -> Result<Found, Refused> {
        let (found, trims) = self.found(job, pool).map_err(Refused::Read)?;
        match found.guid.is_some() || found.timed() {
            false => Err(Refused::NotImported),
            true if job == Job::Trim && !trims && !found.timed() => Err(Refused::NoTrim),
            true => Ok(found),
        }
    }

    /// What they say about `pool`, and whether a disk of it supports TRIM.
    fn found(&self, job: Job, pool: &str) -> Result<(Found, bool), ReadError> {
        let imported = task::pools(self.status.capture())?
            .remove(pool)
            .transpose()?;
        let trims = imported.as_ref().is_some_and(|pool| pool.facts.trims);
        let all = units(text(&self.timers)?);
        let timer = |interval| {
            let unit = all.get(job.timer(interval, pool).as_str());
            unit.map(Timer::new).ok_or(ReadError::InvalidOutput)
        };
        let file = self.files.get(CRON).map(|file| file.as_deref());
        let file = file.transpose().map_err(|error| *error)?;
        let mut properties = properties(&self.properties)?;
        let found = Found {
            guid: imported.map(|pool| pool.guid.to_string()),
            weekly: timer(Interval::Weekly)?,
            monthly: timer(Interval::Monthly)?,
            property: properties
                .get_mut(pool)
                .and_then(|values| values.remove(job.property())),
            cron: file.and_then(|file| cron(file, job.script())),
            cron_runs: all.get("cron.service").is_some_and(Unit::active),
        };
        Ok((found, trims))
    }
}

/// What the operator chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wanted {
    Every(Interval),
    /// Neither a timer nor cron.
    Off,
    /// No timer, and Debian's cron job works on the pool again.
    Cron,
}

/// One command. Each is read back before the next one runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Enable(Interval),
    Disable(Interval),
    LeaveCron,
    ReturnToCron,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimerPlan {
    pub job: Job,
    pub pool: String,
    pub wanted: Wanted,
    pub found: Found,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    Read(ReadError),
    /// The service of OpenZFS puts the name into a shell without quotes.
    Name,
    NotImported,
    /// No disk of the pool supports TRIM.
    NoTrim,
    /// Cron does not run, has no such job or works on the pool already.
    NoCron,
    /// Someone has forbidden this timer.
    Masked,
    /// OpenZFS did not install this timer, or systemd cannot read it.
    NoTimer,
    Unchanged,
}

impl TimerPlan {
    pub fn inspect(
        readings: &Readings,
        job: Job,
        pool: &str,
        wanted: Wanted,
    ) -> Result<Self, Refused> {
        if !valid_pool_name(pool) {
            return Err(Refused::Name);
        }
        let (found, trims) = readings.found(job, pool).map_err(Refused::Read)?;
        match wanted {
            Wanted::Every(_) if found.guid.is_none() => return Err(Refused::NotImported),
            Wanted::Every(_) if job == Job::Trim && !trims => return Err(Refused::NoTrim),
            Wanted::Cron if !found.can_return(job) => return Err(Refused::NoCron),
            _ => {}
        }
        if let Wanted::Every(interval) = wanted {
            match found.timer(interval).load {
                Load::Loaded => {}
                Load::Masked => return Err(Refused::Masked),
                Load::Missing => return Err(Refused::NoTimer),
            }
        }
        let plan = Self {
            job,
            pool: pool.into(),
            wanted,
            found,
        };
        match plan.steps().is_empty() {
            true => Err(Refused::Unchanged),
            false => Ok(plan),
        }
    }

    /// In this order something always works on the pool, unless the operator wants nothing.
    pub fn steps(&self) -> Vec<Step> {
        let found = &self.found;
        let running = |interval: &Interval| !found.timer(*interval).off();
        // Even while cron is stopped: once it runs again, it would work on the pool.
        let by_cron = found.by_cron(self.job) != ByCron::No;
        let mut steps = Vec::new();
        match self.wanted {
            Wanted::Every(interval) => {
                if !found.timer(interval).on() {
                    steps.push(Step::Enable(interval));
                }
                let other = Some(interval.other()).filter(running);
                steps.extend(other.map(Step::Disable));
                if by_cron {
                    steps.push(Step::LeaveCron);
                }
            }
            Wanted::Off | Wanted::Cron => {
                if self.wanted == Wanted::Cron {
                    steps.push(Step::ReturnToCron);
                }
                let timers = INTERVALS.into_iter().filter(running);
                steps.extend(timers.map(Step::Disable));
                if self.wanted == Wanted::Off && by_cron {
                    steps.push(Step::LeaveCron);
                }
            }
        }
        steps
    }

    /// The program and its arguments.
    pub fn command(&self, step: Step) -> (&'static str, Vec<String>) {
        let property = self.job.property();
        let set = |value: &str| vec!["set".into(), "--".into(), format!("{property}={value}")];
        let timer = |verb: &str, interval| {
            let timer = self.job.timer(interval, &self.pool);
            vec![verb.into(), "--now".into(), "--".into(), timer]
        };
        let (program, mut args) = match (step, self.job) {
            (Step::Enable(interval), _) => return (SYSTEMCTL, timer("enable", interval)),
            (Step::Disable(interval), _) => return (SYSTEMCTL, timer("disable", interval)),
            (Step::LeaveCron, _) => (ZFS, set("disable")),
            // Without a value it scrubs every pool, but trims only those on NVMe disks.
            (Step::ReturnToCron, Job::Scrub) => {
                (ZFS, vec!["inherit".into(), "--".into(), property.into()])
            }
            (Step::ReturnToCron, Job::Trim) => (ZFS, set("enable")),
        };
        args.push(self.pool.clone());
        (program, args)
    }

    /// The command as a line to read.
    pub fn line(&self, step: Step) -> String {
        let (program, args) = self.command(step);
        format!("{program} {}", args.join(" "))
    }

    /// What the host says now, if it is still about the same pool.
    pub fn now(&self, readings: &Readings) -> Option<Found> {
        let (now, _) = readings.found(self.job, &self.pool).ok()?;
        (now.guid == self.found.guid).then_some(now)
    }

    /// Whether `now` shows that `step` worked.
    pub fn done(&self, step: Step, now: &Found) -> bool {
        match step {
            Step::Enable(interval) => now.timer(interval).on(),
            Step::Disable(interval) => now.timer(interval).off(),
            Step::LeaveCron => now.by_cron(self.job) == ByCron::No,
            Step::ReturnToCron => now.by_cron(self.job) == ByCron::Yes,
        }
    }

    /// Ends what a failed first step began, if the timer was off before.
    pub fn undo(&self, step: Step) -> Option<Step> {
        match step {
            Step::Enable(interval) if self.found.timer(interval).off() => {
                Some(Step::Disable(interval))
            }
            _ => None,
        }
    }
}

/// When a timer first starts its work after it is switched on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstRun {
    /// It was never on, so it waits.
    NextDate,
    /// A date passed since it was last on, and systemd makes up for it.
    WithinAnHour,
    /// The same, if a date passed since then.
    PerhapsWithinAnHour,
}

/// `used` is when the timer was last on, from the stamp that systemd keeps.
pub fn first_run(interval: Interval, used: Option<u64>, now: u64) -> FirstRun {
    match used {
        None => FirstRun::NextDate,
        Some(used) if used + interval.longest() < now => FirstRun::WithinAnHour,
        Some(_) => FirstRun::PerhapsWithinAnHour,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: [bool; 2] = [true; 2];
    const OFF: [bool; 2] = [false; 2];

    fn plan(
        job: Job,
        wanted: Wanted,
        [weekly, monthly]: [[bool; 2]; 2],
        property: &str,
    ) -> TimerPlan {
        let timer = |[enabled, active]: [bool; 2], when: &str| Timer {
            enabled,
            active,
            load: Load::Loaded,
            when: when.into(),
            files: Vec::new(),
        };
        let found = Found {
            guid: Some("7".into()),
            weekly: timer(weekly, "weekly"),
            monthly: timer(monthly, "monthly"),
            property: Some(property.to_owned()).filter(|value| !value.is_empty()),
            cron: Some("second Sunday".into()),
            cron_runs: true,
        };
        TimerPlan {
            job,
            pool: "tank".into(),
            wanted,
            found,
        }
    }

    fn lines(plan: &TimerPlan) -> Vec<String> {
        plan.steps().iter().map(|step| plan.line(*step)).collect()
    }

    #[test]
    fn the_new_schedule_starts_before_the_old_one_ends() {
        let monthly = Wanted::Every(Interval::Monthly);
        let taken = plan(Job::Scrub, monthly, [ON, OFF], "");
        assert_eq!(
            lines(&taken),
            [
                "/usr/bin/systemctl enable --now -- zfs-scrub-monthly@tank.timer",
                "/usr/bin/systemctl disable --now -- zfs-scrub-weekly@tank.timer",
                "/usr/sbin/zfs set -- org.debian:periodic-scrub=disable tank",
            ]
        );
        let back = plan(Job::Scrub, Wanted::Cron, [OFF, ON], "disable");
        assert_eq!(
            lines(&back),
            [
                "/usr/sbin/zfs inherit -- org.debian:periodic-scrub tank",
                "/usr/bin/systemctl disable --now -- zfs-scrub-monthly@tank.timer",
            ]
        );
        let trim = plan(Job::Trim, Wanted::Cron, [OFF, OFF], "disable");
        assert_eq!(
            lines(&trim),
            ["/usr/sbin/zfs set -- org.debian:periodic-trim=enable tank"]
        );
    }

    #[test]
    fn a_half_finished_change_goes_on_where_it_stopped() {
        let monthly = Wanted::Every(Interval::Monthly);
        assert_eq!(
            plan(Job::Scrub, monthly, [OFF, ON], "").steps(),
            [Step::LeaveCron]
        );
        let both = plan(Job::Scrub, monthly, [ON, ON], "disable");
        assert_eq!(both.steps(), [Step::Disable(Interval::Weekly)]);
        // Enabled, but stopped by hand: neither on nor off.
        let stopped = [true, false];
        let again = plan(Job::Scrub, monthly, [OFF, stopped], "disable");
        assert_eq!(again.steps(), [Step::Enable(Interval::Monthly)]);
        assert_eq!(again.undo(again.steps()[0]), None);
        let off = plan(Job::Scrub, Wanted::Off, [OFF, stopped], "disable");
        assert_eq!(off.steps(), [Step::Disable(Interval::Monthly)]);
        // Off ends the work of cron too.
        let cron = plan(Job::Scrub, Wanted::Off, [OFF, OFF], "");
        assert_eq!(cron.steps(), [Step::LeaveCron]);
        assert_eq!(cron.found.current(Job::Scrub), Some(Wanted::Cron));
        assert_eq!(off.found.current(Job::Scrub), None);
        assert_eq!(plan(Job::Scrub, monthly, [OFF, ON], "disable").steps(), []);
    }

    #[test]
    fn a_step_counts_only_when_the_host_shows_it() {
        let back = plan(Job::Trim, Wanted::Cron, [OFF, ON], "disable");
        let with = |property: &str| Found {
            property: Some(property.into()),
            ..back.found.clone()
        };
        assert!(!back.done(Step::ReturnToCron, &back.found));
        assert!(!back.done(Step::ReturnToCron, &with("auto")));
        assert!(back.done(Step::ReturnToCron, &with("enable")));
        assert!(back.done(Step::LeaveCron, &back.found));
        assert!(!back.done(Step::LeaveCron, &with("enable")));
        assert!(!back.done(Step::Disable(Interval::Monthly), &back.found));
        assert!(back.done(Step::Enable(Interval::Monthly), &back.found));
    }

    #[test]
    fn a_stopped_cron_still_has_to_be_left() {
        for wanted in [Wanted::Off, Wanted::Every(Interval::Weekly)] {
            let mut plan = plan(Job::Scrub, wanted, [OFF, OFF], "");
            plan.found.cron_runs = false;
            assert_eq!(plan.steps().last(), Some(&Step::LeaveCron));
            assert_eq!(
                plan.found.current(Job::Scrub),
                None,
                "neither off nor by cron"
            );
            assert!(!plan.found.can_return(Job::Scrub));
        }
    }

    #[test]
    fn cron_trims_a_pool_without_a_value_only_on_nvme() {
        let without = plan(Job::Trim, Wanted::Cron, [OFF, OFF], "").found;
        assert_eq!(without.by_cron(Job::Trim), ByCron::OnlyNvme);
        assert_eq!(without.current(Job::Trim), None);
        assert!(
            without.can_return(Job::Trim),
            "the operator can make it certain"
        );
        let with = plan(Job::Trim, Wanted::Cron, [OFF, OFF], "enable").found;
        assert_eq!(with.current(Job::Trim), Some(Wanted::Cron));
        assert!(!with.can_return(Job::Trim));
    }

    #[test]
    fn a_changed_timer_names_its_files_and_dates() {
        let read = |text: &str| Timer::new(&units(text)["t"]);
        let calendar =
            |at: &str| format!("TimersCalendar={{ OnCalendar={at} ; next_elapse=@9 }}\n");
        let packaged = read(&format!(
            "Id=t\nLoadState=loaded\nActiveState=active\nUnitFileState=enabled\nFragmentPath=/usr/lib/systemd/system/t\nDropInPaths=\n{}",
            calendar("*-*-01 00:00:00")
        ));
        assert!(packaged.packaged(Interval::Monthly) && packaged.on());
        assert!(!packaged.packaged(Interval::Weekly));
        let changed = read(&format!(
            "Id=t\nLoadState=loaded\nFragmentPath=/etc/systemd/system/t\nDropInPaths=/etc/a.conf /run/b.conf\n{}",
            calendar("*-*-15 04:00:00")
        ));
        assert_eq!(changed.when, "*-*-15 04:00:00");
        assert_eq!(
            changed.files,
            ["/etc/systemd/system/t", "/etc/a.conf", "/run/b.conf"]
        );
        assert_eq!(read("Id=t\nLoadState=masked\n").load, Load::Masked);
        assert_eq!(read("Id=t\nLoadState=not-found\n").load, Load::Missing);
    }

    #[test]
    fn the_first_run_depends_on_the_last_use() {
        let now = 100 * DAY;
        let first = |interval, days: u64| first_run(interval, Some(now - days * DAY), now);
        assert_eq!(first_run(Interval::Weekly, None, now), FirstRun::NextDate);
        assert_eq!(first(Interval::Weekly, 8), FirstRun::WithinAnHour);
        assert_eq!(first(Interval::Weekly, 6), FirstRun::PerhapsWithinAnHour);
        assert_eq!(first(Interval::Monthly, 31), FirstRun::PerhapsWithinAnHour);
        assert_eq!(first(Interval::Monthly, 32), FirstRun::WithinAnHour);
    }
}
