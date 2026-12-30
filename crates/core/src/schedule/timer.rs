//! The timers of OpenZFS for the scrub or TRIM of one pool, the time that Zino may give to one of
//! them, and the way from Debian's cron job and back (ADR 0006). `serve` and the helper build the
//! same plan from their own readings.

use serde::{Deserialize, Serialize};

use super::{CRON, Files, Unit, Work, cron, properties, text, units};
use crate::calendar::Calendar;
use crate::maintenance::valid_pool_name;
use crate::query::{Query, Run, Runner, SYSTEMCTL, ZFS};
use crate::reason::Reason;
use crate::share::plan::HEADER;
use crate::task;
use crate::zpool::ReadError;

/// Where units and drop-ins of the host are.
pub const DIRECTORY: &str = "/etc/systemd/system";
/// Zino's drop-in for one timer.
pub const OWN_NAME: &str = "zino.conf";
/// The timer that carries a time of its own. If its file is lost, a pool is still scrubbed every
/// month, as by Debian's cron job, and not every week.
const CARRIER: Interval = Interval::Monthly;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    Scrub,
    Trim,
}

pub const JOBS: [Job; 2] = [Job::Scrub, Job::Trim];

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

    /// The packaged calendar as systemd shows it.
    pub fn calendar(self) -> &'static str {
        match self {
            Self::Weekly => "Mon *-*-* 00:00:00",
            Self::Monthly => "*-*-01 00:00:00",
        }
    }
}

impl Job {
    pub fn name(self) -> &'static str {
        match self {
            Self::Scrub => "scrub",
            Self::Trim => "trim",
        }
    }

    pub fn work(self) -> Work {
        match self {
            Self::Scrub => Work::Scrub,
            Self::Trim => Work::Trim,
        }
    }

    pub fn of(work: Work) -> Option<Self> {
        JOBS.into_iter().find(|job| job.work() == work)
    }

    /// The property of Debian's cron job.
    pub fn property(self) -> &'static str {
        match self {
            Self::Scrub => "org.debian:periodic-scrub",
            Self::Trim => "org.debian:periodic-trim",
        }
    }

    pub(super) fn script(self) -> &'static str {
        match self {
            Self::Scrub => "/usr/lib/zfs-linux/scrub",
            Self::Trim => "/usr/lib/zfs-linux/trim",
        }
    }

    pub fn timer(self, interval: Interval, pool: &str) -> String {
        format!("{}{pool}.timer", self.template(interval))
    }

    /// The name of the pool stays as it is, also with a `-`: the service gives it to `zpool` as the
    /// unit has it, and every character of [`valid_pool_name`] may stand in the name of a unit.
    fn template(self, interval: Interval) -> String {
        format!("zfs-{}-{}@", self.name(), interval.name())
    }

    /// The timer that Zino may give a time of its own.
    pub fn carrier(self, pool: &str) -> String {
        self.timer(CARRIER, pool)
    }

    /// Zino's drop-in for it.
    pub fn own_file(self, pool: &str) -> String {
        format!("{DIRECTORY}/{}.d/{OWN_NAME}", self.carrier(pool))
    }

    /// The work and the pool of `zfs-scrub@tank.service`.
    pub(super) fn of_service(service: &str) -> Option<(Self, &str)> {
        let (kind, pool) = service.strip_suffix(".service")?.split_once('@')?;
        let name = kind.strip_prefix("zfs-")?;
        let job = JOBS.into_iter().find(|job| job.name() == name)?;
        Some((job, pool))
    }
}

/// Whether OpenZFS installs the template of `timer`.
pub fn of_openzfs(timer: &str) -> bool {
    let of = |job: Job| INTERVALS.map(|interval| job.template(interval));
    JOBS.into_iter().flat_map(of).any(|t| timer.starts_with(&t))
}

/// What Zino's file for a timer holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Own {
    #[default]
    None,
    Time(Calendar),
    /// Changed by hand, or no plain file of root.
    Foreign,
}

impl Own {
    pub fn of(text: &str) -> Self {
        let time = text
            .lines()
            .last()
            .and_then(|l| l.strip_prefix(ON_CALENDAR));
        match time.and_then(|time| Calendar::parse(time).ok()) {
            Some(time) if write(&time) == text => Self::Time(time),
            _ => Self::Foreign,
        }
    }
}

const ON_CALENDAR: &str = "OnCalendar=";

/// The text of Zino's file. The empty setting takes away the packaged date.
pub fn write(time: &Calendar) -> String {
    let time = time.as_str();
    format!("{HEADER}[Timer]\n{ON_CALENDAR}\n{ON_CALENDAR}{time}\n")
}

/// What [`Unit::when`] says, with the date for the word of an interval.
pub(super) fn full(when: &str) -> &str {
    let packaged = INTERVALS.into_iter().find(|i| i.name() == when);
    packaged.map_or(when, |interval| interval.calendar())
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

    /// Its date in the form of systemd. Several ones are joined and equal no single one.
    pub fn calendar(&self) -> &str {
        full(&self.when)
    }

    fn runs(&self, time: &Calendar) -> bool {
        self.calendar() == time.as_str()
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
    /// Zino's file on disk. systemd may not have read it yet.
    pub own: Own,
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
        let at = |timer: &Timer| Calendar::parse(timer.calendar()).ok().map(Wanted::At);
        match (self.by_cron(job), self.cron_runs) {
            (ByCron::No, _) if self.weekly.on() && self.monthly.off() => at(&self.weekly),
            (ByCron::No, _) if self.weekly.off() && self.monthly.on() => at(&self.monthly),
            (ByCron::No, _) if !self.timed() => Some(Wanted::Off),
            (ByCron::Yes, true) if !self.timed() => Some(Wanted::Cron),
            _ => None,
        }
    }

    /// Files of someone else that change the timer.
    pub fn others(&self, interval: Interval, own: &str) -> Vec<&str> {
        let files = self.timer(interval).files.iter().map(String::as_str);
        files.filter(|file| *file != own).collect()
    }
}

/// What a plan is built from.
pub struct Readings {
    pub status: Run,
    pub timers: Run,
    pub properties: Run,
    pub files: Files,
    /// What Zino's files for scrub and TRIM hold, in the order of [`JOBS`].
    pub own: [Result<Own, ReadError>; 2],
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
        let [scrub, trim] = JOBS.map(|job| runner.timer_file(job.carrier(pool)));
        let (status, timers, properties, files, (scrub, trim)) = futures_util::future::join5(
            runner.run(Query::TaskStatus),
            runner.run(query(pool)?),
            runner.run(Query::ScheduleProperties),
            runner.schedule_files(),
            futures_util::future::join(scrub, trim),
        )
        .await;
        Ok(Self {
            status,
            timers,
            properties,
            files,
            own: [scrub, trim],
        })
    }

    /// What a form shows about a pool. A timer of one that is not imported can go off.
    pub fn about(&self, job: Job, pool: &str) -> Result<Found, Refused> {
        let (found, trims) = self.found(job, pool).map_err(Refused::Read)?;
        let left = found.timed() || matches!(found.own, Own::Time(_));
        match found.guid.is_some() || left {
            false => Err(Refused::NotImported),
            true if job == Job::Trim && !trims && !left => Err(Refused::NoTrim),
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
        let [scrub, trim] = &self.own;
        let own = match job {
            Job::Scrub => scrub,
            Job::Trim => trim,
        };
        let found = Found {
            own: own.clone()?,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wanted {
    /// A timer at this time, in the full form of systemd.
    At(Calendar),
    /// Neither a timer nor cron.
    Off,
    /// No timer, and Debian's cron job works on the pool again.
    Cron,
}

/// One change. Each is read back before the next one starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Write Zino's file, or remove it, and let systemd read it.
    Time(Option<Calendar>),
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
    /// Zino's file was changed by hand.
    Foreign,
    Unchanged,
}

impl Refused {
    /// The reason of the helper for the same.
    pub fn reason(self) -> Reason {
        match self {
            Self::Read(_) => Reason::StatusFailed,
            Self::Name => Reason::InvalidPool,
            Self::NotImported => Reason::UnknownPool,
            Self::NoTrim => Reason::Unsupported,
            Self::Masked => Reason::TimerMasked,
            Self::NoTimer => Reason::TimerMissing,
            Self::Foreign => Reason::ForeignFile,
            Self::NoCron | Self::Unchanged => Reason::Stale,
        }
    }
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
            Wanted::At(_) if found.guid.is_none() => return Err(Refused::NotImported),
            Wanted::At(_) if job == Job::Trim && !trims => return Err(Refused::NoTrim),
            Wanted::Cron if !found.can_return(job) => return Err(Refused::NoCron),
            _ => {}
        }
        let plan = Self {
            job,
            pool: pool.into(),
            wanted,
            found,
        };
        if let Some((interval, own)) = plan.timer() {
            match plan.found.timer(interval).load {
                Load::Loaded => {}
                Load::Masked => return Err(Refused::Masked),
                Load::Missing => return Err(Refused::NoTimer),
            }
            if own.is_some() && plan.found.own == Own::Foreign {
                return Err(Refused::Foreign);
            }
        }
        match plan.steps().is_empty() {
            true => Err(Refused::Unchanged),
            false => Ok(plan),
        }
    }

    fn own_file(&self) -> String {
        self.job.own_file(&self.pool)
    }

    /// Whether systemd has read Zino's file, which may be gone meanwhile.
    fn carries(&self, now: &Found) -> bool {
        now.timer(CARRIER).files.contains(&self.own_file())
    }

    /// The timer that is to run, and the time that Zino's file has to give it, if any.
    pub fn timer(&self) -> Option<(Interval, Option<&Calendar>)> {
        let Wanted::At(time) = &self.wanted else {
            return None;
        };
        let found = &self.found;
        // Without Zino's file the carrier would run at another time.
        let own =
            matches!(found.own, Own::Time(_)) || found.own == Own::None && self.carries(found);
        let fits = |interval: &Interval| match own && *interval == CARRIER {
            false => found.timer(*interval).runs(time),
            true => {
                let others = found.others(CARRIER, &self.own_file());
                others.is_empty() && time.as_str() == CARRIER.calendar()
            }
        };
        Some(match INTERVALS.into_iter().find(fits) {
            Some(interval) => (interval, None),
            None => (CARRIER, Some(time)),
        })
    }

    /// Whether Zino's file has this time, or is not there, and systemd knows it.
    fn holds(&self, time: Option<&Calendar>, now: &Found) -> bool {
        match (time, &now.own) {
            // Nobody else's file goes away.
            (None, Own::Foreign) => true,
            (None, own) => *own == Own::None && !self.carries(now),
            (Some(time), Own::Time(own)) => {
                own == time && self.carries(now) && now.timer(CARRIER).runs(time)
            }
            (Some(_), _) => false,
        }
    }

    /// In this order something always works on the pool, unless the operator wants nothing.
    pub fn steps(&self) -> Vec<Step> {
        let found = &self.found;
        let running = |interval: &Interval| !found.timer(*interval).off();
        // Even while cron is stopped: once it runs again, it would work on the pool.
        let by_cron = found.by_cron(self.job) != ByCron::No;
        let timer = self.timer();
        let own = timer.and_then(|(_, own)| own);
        let time = (!self.holds(own, found)).then(|| Step::Time(own.cloned()));
        let mut steps = Vec::new();
        if let Some((interval, _)) = timer {
            // The time of the other timer changes only once this one runs.
            let (first, last) = match interval == CARRIER {
                true => (time, None),
                false => (None, time),
            };
            steps.extend(first);
            if !found.timer(interval).on() {
                steps.push(Step::Enable(interval));
            }
            let other = Some(interval.other()).filter(running);
            steps.extend(other.map(Step::Disable));
            steps.extend(last);
        } else {
            if self.wanted == Wanted::Cron {
                steps.push(Step::ReturnToCron);
            }
            steps.extend(INTERVALS.into_iter().filter(running).map(Step::Disable));
            steps.extend(time);
        }
        if self.wanted != Wanted::Cron && by_cron {
            steps.push(Step::LeaveCron);
        }
        steps
    }

    /// The program and its arguments.
    pub fn command(&self, step: &Step) -> (&'static str, Vec<String>) {
        let property = self.job.property();
        let set = |value: &str| vec!["set".into(), "--".into(), format!("{property}={value}")];
        let timer = |verb: &str, interval: &Interval| {
            let timer = self.job.timer(*interval, &self.pool);
            vec![verb.into(), "--now".into(), "--".into(), timer]
        };
        let (program, mut args) = match (step, self.job) {
            (Step::Time(_), _) => return (SYSTEMCTL, vec!["daemon-reload".into()]),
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
    pub fn line(&self, step: &Step) -> String {
        let (program, args) = self.command(step);
        format!("{program} {}", args.join(" "))
    }

    /// The step for a list of what is left, where a file counts too.
    pub fn left(&self, step: &Step) -> String {
        let (file, line) = (self.own_file(), self.line(step));
        match step {
            Step::Time(Some(time)) => {
                format!("{file} with {ON_CALENDAR}{}, then {line}", time.as_str())
            }
            Step::Time(None) => format!("Remove {file}, then {line}"),
            _ => line,
        }
    }

    /// What the host says now, if it is still about the same pool.
    pub fn now(&self, readings: &Readings) -> Option<Found> {
        let (now, _) = readings.found(self.job, &self.pool).ok()?;
        (now.guid == self.found.guid).then_some(now)
    }

    /// Whether `now` shows that `step` worked.
    pub fn done(&self, step: &Step, now: &Found) -> bool {
        match step {
            Step::Time(time) => {
                let runs = match (&self.wanted, self.timer()) {
                    (Wanted::At(time), Some((CARRIER, _))) => now.timer(CARRIER).runs(time),
                    _ => true,
                };
                runs && self.holds(time.as_ref(), now)
            }
            Step::Enable(interval) => now.timer(*interval).on(),
            Step::Disable(interval) => now.timer(*interval).off(),
            Step::LeaveCron => now.by_cron(self.job) == ByCron::No,
            Step::ReturnToCron => now.by_cron(self.job) == ByCron::Yes,
        }
    }

    /// What takes back these first steps, of which the last one failed. Once a former schedule was
    /// touched, the change stays as far as it came.
    pub fn undo(&self, tried: &[Step]) -> Vec<Step> {
        let mut back = Vec::new();
        for step in tried.iter().rev() {
            match step {
                Step::Time(_) => back.push(Step::Time(match &self.found.own {
                    Own::Time(time) => Some(time.clone()),
                    _ => None,
                })),
                Step::Enable(interval) if self.found.timer(*interval).off() => {
                    back.push(Step::Disable(*interval));
                }
                Step::Enable(_) => {}
                _ => return Vec::new(),
            }
        }
        back
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: [bool; 2] = [true; 2];
    const OFF: [bool; 2] = [false; 2];
    const SATURDAY: &str = "Sat *-*-* 03:00:00";

    fn time(text: &str) -> Calendar {
        Calendar::parse(text).unwrap()
    }

    fn every(interval: Interval) -> Wanted {
        Wanted::At(time(interval.calendar()))
    }

    /// The host after systemd has read Zino's file with this time.
    fn carrying(found: &Found, at: &str) -> Found {
        let mut found = found.clone();
        found.own = Own::Time(time(at));
        found.monthly.when = at.into();
        found.monthly.files = vec![Job::Scrub.own_file("tank")];
        found
    }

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
            own: Own::None,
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
        plan.steps().iter().map(|step| plan.line(step)).collect()
    }

    #[test]
    fn the_new_schedule_starts_before_the_old_one_ends() {
        let monthly = every(Interval::Monthly);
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
        let monthly = every(Interval::Monthly);
        assert_eq!(
            plan(Job::Scrub, monthly.clone(), [OFF, ON], "").steps(),
            [Step::LeaveCron]
        );
        let both = plan(Job::Scrub, monthly.clone(), [ON, ON], "disable");
        assert_eq!(both.steps(), [Step::Disable(Interval::Weekly)]);
        // Enabled, but stopped by hand: neither on nor off.
        let stopped = [true, false];
        let again = plan(Job::Scrub, monthly.clone(), [OFF, stopped], "disable");
        assert_eq!(again.steps(), [Step::Enable(Interval::Monthly)]);
        assert_eq!(again.undo(&again.steps()), []);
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
        assert!(!back.done(&Step::ReturnToCron, &back.found));
        assert!(!back.done(&Step::ReturnToCron, &with("auto")));
        assert!(back.done(&Step::ReturnToCron, &with("enable")));
        assert!(back.done(&Step::LeaveCron, &back.found));
        assert!(!back.done(&Step::LeaveCron, &with("enable")));
        assert!(!back.done(&Step::Disable(Interval::Monthly), &back.found));
        assert!(back.done(&Step::Enable(Interval::Monthly), &back.found));
    }

    #[test]
    fn a_stopped_cron_still_has_to_be_left() {
        for wanted in [Wanted::Off, every(Interval::Weekly)] {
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
    fn a_schedule_describes_the_pool_only_if_nothing_else_works_on_it() {
        let found = |timers, property| plan(Job::Scrub, Wanted::Off, timers, property).found;
        let current = |timers, property| found(timers, property).current(Job::Scrub);
        let (weekly, monthly) = (Interval::Weekly, Interval::Monthly);
        assert_eq!(current([ON, OFF], "disable"), Some(every(weekly)));
        assert_eq!(current([OFF, ON], "disable"), Some(every(monthly)));
        assert_eq!(current([ON, ON], "disable"), None);
        assert_eq!(current([ON, OFF], ""), None);
        // Without the pool or without the job, cron does nothing.
        for missing in [
            (|found: &mut Found| found.guid = None) as fn(&mut Found),
            |found| found.cron = None,
        ] {
            let mut found = found([OFF, OFF], "enable");
            assert_eq!(found.by_cron(Job::Scrub), ByCron::Yes);
            missing(&mut found);
            assert_eq!(found.by_cron(Job::Scrub), ByCron::No);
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
        assert!(packaged.files.is_empty() && packaged.on());
        assert_eq!(
            (packaged.when.as_str(), packaged.calendar()),
            ("monthly", "*-*-01 00:00:00")
        );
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
    fn a_time_of_its_own_goes_into_one_file() {
        let at = |found: Found, wanted: &Wanted| TimerPlan {
            wanted: wanted.clone(),
            found,
            ..plan(Job::Scrub, Wanted::Off, [OFF, OFF], "disable")
        };
        let saturday = Wanted::At(time(SATURDAY));
        let own = Step::Time(Some(time(SATURDAY)));
        let (monthly, weekly) = (Interval::Monthly, Interval::Weekly);
        let none = plan(Job::Scrub, saturday.clone(), [OFF, OFF], "");
        let steps = [own.clone(), Step::Enable(monthly), Step::LeaveCron];
        assert_eq!(none.steps(), steps);
        // Up to the timer everything goes back, later nothing.
        assert_eq!(none.undo(&steps[..1]), [Step::Time(None)]);
        let back = [Step::Disable(monthly), Step::Time(None)];
        assert_eq!(none.undo(&steps[..2]), back);
        assert_eq!(none.undo(&steps), []);
        let from_weekly = plan(Job::Scrub, saturday.clone(), [ON, OFF], "disable");
        let steps = [own.clone(), Step::Enable(monthly), Step::Disable(weekly)];
        assert_eq!(from_weekly.steps(), steps);
        // A timer that is on gets the time without a pause.
        let on = plan(Job::Scrub, saturday.clone(), [OFF, ON], "disable");
        assert_eq!(on.steps(), std::slice::from_ref(&own));
        assert!(!on.done(&own, &on.found));
        let set = carrying(&on.found, SATURDAY);
        assert!(on.done(&own, &set));
        assert_eq!(at(set.clone(), &saturday).steps(), []);
        assert_eq!(set.current(Job::Scrub), Some(saturday.clone()));

        // It is not done before systemd runs the time, and nothing is left only without the file.
        let mut unread = set.clone();
        unread.monthly.when = monthly.calendar().into();
        assert!(!on.done(&own, &unread));
        let back = at(set.clone(), &every(monthly));
        let gone = Step::Time(None);
        assert!(back.done(&gone, &on.found) && !back.done(&gone, &set));
        let mut still = set.clone();
        still.own = Own::None;
        assert!(!back.done(&gone, &still));
        assert!(back.left(&gone).starts_with("Remove /etc/systemd/system/"));
        // A timer that was enabled already stays that when the time goes back.
        let half = plan(
            Job::Scrub,
            saturday.clone(),
            [OFF, [true, false]],
            "disable",
        );
        let tried = [own.clone(), Step::Enable(monthly)];
        assert_eq!(half.undo(&tried), [Step::Time(None)]);

        // Another time replaces it, and taking it back brings the former one.
        let sunday = at(set.clone(), &Wanted::At(time("Sun *-*-* 01:00:00")));
        let step = Step::Time(Some(time("Sun *-*-* 01:00:00")));
        assert_eq!(sunday.steps(), std::slice::from_ref(&step));
        assert_eq!(sunday.undo(&[step]), std::slice::from_ref(&own));

        // The packaged dates and Off need no file.
        let steps = at(set.clone(), &every(monthly)).steps();
        assert_eq!(steps, [Step::Time(None)]);
        assert_eq!(
            at(set.clone(), &every(weekly)).steps(),
            [
                Step::Enable(weekly),
                Step::Disable(monthly),
                Step::Time(None)
            ]
        );
        assert_eq!(
            at(set.clone(), &Wanted::Off).steps(),
            [Step::Disable(monthly), Step::Time(None)]
        );

        // With a date of the operator, only a file brings the packaged one.
        let mut operator = set.clone();
        operator.monthly.files.insert(0, "/etc/later.conf".into());
        let steps = at(operator, &every(monthly)).steps();
        let packaged = Step::Time(Some(time(monthly.calendar())));
        assert_eq!(steps, [packaged]);
    }

    #[test]
    fn a_killed_helper_leaves_what_the_next_plan_finishes_or_removes() {
        let saturday = Wanted::At(time(SATURDAY));
        let own = Step::Time(Some(time(SATURDAY)));
        // The file is there, but systemd has not read it.
        let mut written = plan(Job::Scrub, saturday, [OFF, ON], "disable");
        written.found.own = Own::Time(time(SATURDAY));
        assert_eq!(written.steps(), [own]);
        written.wanted = every(Interval::Monthly);
        assert_eq!(written.steps(), [Step::Time(None)]);
        // The file is gone, but systemd still has it.
        written.found = carrying(&written.found, SATURDAY);
        written.found.own = Own::None;
        assert_eq!(written.steps(), [Step::Time(None)]);
        written.wanted = Wanted::Off;
        let steps = [Step::Disable(Interval::Monthly), Step::Time(None)];
        assert_eq!(written.steps(), steps);
    }

    #[test]
    fn a_file_changed_by_hand_stays() {
        let mut plan = plan(Job::Scrub, Wanted::Off, [OFF, ON], "disable");
        plan.found = carrying(&plan.found, SATURDAY);
        plan.found.own = Own::Foreign;
        assert_eq!(plan.steps(), [Step::Disable(Interval::Monthly)]);
        plan.wanted = every(Interval::Weekly);
        let steps = [
            Step::Enable(Interval::Weekly),
            Step::Disable(Interval::Monthly),
        ];
        assert_eq!(plan.steps(), steps);
        // Its own date needs no change, another one would need the file.
        plan.wanted = Wanted::At(time(SATURDAY));
        assert_eq!(plan.steps(), []);
        plan.wanted = every(Interval::Monthly);
        assert!(plan.timer().unwrap().1.is_some());
    }

    #[test]
    fn the_file_is_one_date_or_foreign() {
        let text = write(&time(SATURDAY));
        assert_eq!(
            text,
            "# Written by Zino. It does not touch this file after a change by hand.\n[Timer]\nOnCalendar=\nOnCalendar=Sat *-*-* 03:00:00\n"
        );
        assert_eq!(Own::of(&text), Own::Time(time(SATURDAY)));
        for other in [
            String::new(),
            format!("{text}# mine\n"),
            text.replace("Zino", "me"),
            text.replace("[Timer]\n", "[Timer]\nPersistent=false\n"),
            text.replace("Sat", "%i"),
            text.trim_end().into(),
            text.replace('\n', "\r\n"),
        ] {
            assert_eq!(Own::of(&other), Own::Foreign, "{other}");
        }
    }

    #[test]
    fn names_of_pools_stay_as_they_are_in_units_and_directories() {
        for pool in ["my-pool", "a_b", "a:b", "v1.2", "x-", "a.timer"] {
            let file = Job::Trim.own_file(pool);
            let directory = format!("/etc/systemd/system/zfs-trim-monthly@{pool}.timer.d/");
            assert_eq!(file, format!("{directory}zino.conf"));
            let service = format!("zfs-trim@{pool}.service");
            assert_eq!(Job::of_service(&service), Some((Job::Trim, pool)));
        }
        assert_eq!(Job::of_service("zfs-zed@x.service"), None);
        assert!(of_openzfs("zfs-trim-weekly@a.timer") && !of_openzfs("usb.timer"));
    }
}
