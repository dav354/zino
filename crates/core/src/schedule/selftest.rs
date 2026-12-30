//! Zino's own timers for the self-tests of disks. `serve` and the helper build the same plan from
//! their own readings.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::timer::{DIRECTORY, OWN_NAME, Own, full, write};
use super::{DAY, Unit, Work, text, units};
use crate::calendar::{Calendar, Dates};
use crate::discovery::{Topology, pool_status};
use crate::maintenance::valid_pool_name;
use crate::query::{Query, Run, SYSTEMCTL};
use crate::zpool::ReadError;

/// systemd enables an instance with a link in this directory.
pub const ENABLED: &str = "/etc/systemd/system/timers.target.wants";
pub const DISKS: &str = "/dev/disk/by-id";
pub const PREFIX: &str = "zino-selftest-";

/// One of Zino's unit files. They have no variable part.
pub struct UnitFile {
    pub name: &'static str,
    pub path: &'static str,
    /// What Zino writes now, then every text of a former release. Never drop one: a file with
    /// any of them was not changed by hand.
    pub texts: &'static [&'static str],
}

/// For each test the service first, so that no timer is there without it.
pub static UNITS: [[UnitFile; 2]; 2] = [
    [
        UnitFile {
            name: "zino-selftest-short@.service",
            path: "/etc/systemd/system/zino-selftest-short@.service",
            texts: &[include_str!("units/zino-selftest-short@.service")],
        },
        UnitFile {
            name: "zino-selftest-short@.timer",
            path: "/etc/systemd/system/zino-selftest-short@.timer",
            texts: &[include_str!("units/zino-selftest-short@.timer")],
        },
    ],
    [
        UnitFile {
            name: "zino-selftest-long@.service",
            path: "/etc/systemd/system/zino-selftest-long@.service",
            texts: &[include_str!("units/zino-selftest-long@.service")],
        },
        UnitFile {
            name: "zino-selftest-long@.timer",
            path: "/etc/systemd/system/zino-selftest-long@.timer",
            texts: &[include_str!("units/zino-selftest-long@.timer")],
        },
    ],
];

/// The two tests of a disk. Each has a schedule and unit files of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Test {
    Short,
    Long,
}

pub const TESTS: [Test; 2] = [Test::Short, Test::Long];

impl Test {
    pub fn name(self) -> &'static str {
        match self {
            Self::Short => "short",
            Self::Long => "long",
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::Short => Self::Long,
            Self::Long => Self::Short,
        }
    }

    pub fn work(self) -> Work {
        match self {
            Self::Short => Work::ShortSelfTest,
            Self::Long => Work::LongSelfTest,
        }
    }

    /// The date in Zino's unit file, as systemd prints it.
    pub fn date(self) -> &'static str {
        match self {
            Self::Short => "Mon *-*-01..14,18..31 00:00:00",
            Self::Long => "*-*-15 00:00:00",
        }
    }

    pub fn units(self) -> &'static [UnitFile; 2] {
        &UNITS[self as usize]
    }

    /// What the names of its units begin with.
    fn prefix(self) -> String {
        format!("{PREFIX}{}@", self.name())
    }

    /// All its timers, as a pattern of systemd.
    pub fn timers(self) -> String {
        format!("{}*.timer", self.prefix())
    }

    /// Its unit for a disk, with the suffix `timer` or `service`.
    pub fn unit(self, disk: &str, suffix: &str) -> String {
        format!("{}{}.{suffix}", self.prefix(), escape(disk))
    }

    /// The disk of one of its units, such as `ata-X` for `zino-selftest-long@ata\x2dX.timer`.
    pub fn disk(self, unit: &str) -> Option<String> {
        let instance = unit.strip_prefix(&self.prefix())?;
        let timer = instance.strip_suffix(".timer");
        unescape(timer.or(instance.strip_suffix(".service"))?)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    Absent,
    Current,
    /// The text of a former release, by its place in the list.
    Former(usize),
    /// Somebody changed it by hand.
    Foreign,
}

impl UnitFile {
    pub(super) fn state(&self, found: Option<&str>) -> FileState {
        let Some(found) = found else {
            return FileState::Absent;
        };
        match self.texts.iter().position(|text| *text == found) {
            Some(0) => FileState::Current,
            Some(former) => FileState::Former(former),
            None => FileState::Foreign,
        }
    }

    /// The text that puts a file back into `state`; `None` removes it.
    pub fn text(&self, state: FileState) -> Option<&'static str> {
        match state {
            FileState::Current => self.texts.first().copied(),
            FileState::Former(former) => self.texts.get(former).copied(),
            FileState::Absent | FileState::Foreign => None,
        }
    }
}

/// What the host has besides the answers of commands.
#[derive(Debug, Clone)]
pub struct Host {
    /// The unit files that exist, by name.
    pub units: BTreeMap<&'static str, Result<String, ReadError>>,
    /// The enabled timers with Zino's prefix.
    pub enabled: Result<BTreeSet<String>, ReadError>,
    /// What Zino's files with a time hold, by timer.
    pub own: Result<BTreeMap<String, Own>, ReadError>,
    /// Each name in [`DISKS`] of a whole disk, with the kernel's name of that disk.
    pub names: Result<BTreeMap<String, String>, ReadError>,
    /// The kernel's name of the disk behind each device node asked for, if it is there.
    pub nodes: BTreeMap<String, String>,
    /// Whether `smartctl` is installed.
    pub smartctl: bool,
}

impl Host {
    /// Without disks, tools and timers.
    pub fn empty() -> Self {
        Self {
            units: BTreeMap::new(),
            enabled: Ok(BTreeSet::new()),
            own: Ok(BTreeMap::new()),
            names: Ok(BTreeMap::new()),
            nodes: BTreeMap::new(),
            smartctl: false,
        }
    }

    /// Nobody could read it.
    pub fn unread() -> Self {
        Self {
            enabled: Err(ReadError::CommandFailed),
            own: Err(ReadError::CommandFailed),
            names: Err(ReadError::CommandFailed),
            ..Self::empty()
        }
    }
}

/// An instance only gets names with characters that need no thought in a unit file or a path.
pub fn valid_disk_name(name: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"._:+=@-".contains(&b);
    let timer = |name| format!("zino-selftest-short@{}.service", escape(name)).len();
    !name.is_empty() && name.bytes().all(plain) && ![".", ".."].contains(&name) && timer(name) < 256
}

/// Like `systemd-escape`, so that `%I` gives the name back.
fn escape(name: &str) -> String {
    let mut escaped = String::new();
    for (index, b) in name.bytes().enumerate() {
        let plain = b.is_ascii_alphanumeric() || b":_".contains(&b) || (b == b'.' && index > 0);
        match plain {
            true => escaped.push(char::from(b)),
            false => escaped.push_str(&format!("\\x{b:02x}")),
        }
    }
    escaped
}

/// The name of the disk in the instance of a unit, if Zino could have written it.
fn unescape(instance: &str) -> Option<String> {
    let mut name = String::new();
    let mut parts = instance.split("\\x");
    name.push_str(parts.next()?);
    for part in parts {
        let code = part.get(..2)?;
        name.push(char::from(u8::from_str_radix(code, 16).ok()?));
        name.push_str(part.get(2..)?);
    }
    (valid_disk_name(&name) && escape(&name) == instance).then_some(name)
}

/// The calendar of a timer in a word, or as systemd reads another one.
pub fn calendar(when: &str) -> &str {
    match when {
        "" => "without a date",
        when if when == Test::Short.date() => "weekly",
        when if when == Test::Long.date() => "monthly",
        when => when,
    }
}

/// So long before the date of a long test a short one can still begin after it, and so long after
/// its date it can still run: its start is spread over six hours, and a large disk needs a day or
/// two.
const BEFORE: u64 = 2 * 60 * 60;
const AFTER: u64 = 2 * DAY + 6 * 60 * 60;

/// Whether a short test can begin while a long one runs, as far as these dates tell.
pub fn can_meet(short: &Dates, long: &Dates) -> bool {
    let never_apart = |dates: &Dates| {
        let mut pairs = dates.next.windows(2);
        pairs.len() > 0 && pairs.all(|pair| pair[1].at - pair[0].at < BEFORE + AFTER)
    };
    let meet = |long: u64, short: u64| short + BEFORE > long && short < long + AFTER;
    let mut dates = long.next.iter();
    never_apart(short)
        || never_apart(long)
        || dates.any(|long| short.next.iter().any(|short| meet(long.at, short.at)))
}

/// Names that tell model and serial number come before numbers.
fn rank(name: &str) -> (usize, usize, &str) {
    let numbers = ["nvme-eui.", "nvme-nvme.", "nvme-uuid."];
    let groups = ["ata-", "nvme-", "scsi-", "usb-", "wwn-"];
    let group = match numbers.iter().any(|prefix| name.starts_with(prefix)) {
        true => None,
        false => groups.iter().position(|prefix| name.starts_with(prefix)),
    };
    (group.unwrap_or(groups.len()), name.len(), name)
}

/// One timer of a disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    pub enabled: bool,
    pub active: bool,
    /// Its date in the form of systemd; empty as long as there is none.
    pub when: String,
    /// Zino's file with a time. systemd may not have read it yet.
    pub own: Own,
    /// Whether systemd has read a file under that name.
    pub carries: bool,
    /// Files of somebody else that change the timer.
    pub files: Vec<String>,
}

impl Timer {
    fn new(id: &str, enabled: bool, own: Own, unit: Option<&Unit<'_>>) -> Self {
        let when = unit.map(Unit::when).unwrap_or_default();
        let files = unit.map(|unit| unit.paths("DropInPaths"));
        let (mine, files): (Vec<_>, _) = files
            .unwrap_or_default()
            .into_iter()
            .partition(|file| *file == own_file(id));
        Self {
            enabled,
            active: unit.is_some_and(Unit::active),
            when: full(&when).into(),
            own,
            carries: !mine.is_empty(),
            files,
        }
    }

    pub fn on(&self) -> bool {
        self.enabled && self.active
    }

    fn off(&self) -> bool {
        !self.enabled && !self.active
    }

    /// Whether Zino gave it a time of its own that is still there.
    fn timed(&self) -> bool {
        match self.own {
            Own::Time(_) => true,
            Own::None => self.carries,
            Own::Foreign => false,
        }
    }

    /// Whether it runs at `time` only with a file of Zino. `packaged` is the date without any file.
    fn needs(&self, packaged: &str, time: &Calendar) -> bool {
        let others = !self.files.is_empty() || self.own == Own::Foreign;
        match (others, self.timed()) {
            (false, _) => time.as_str() != packaged,
            (true, false) => time.as_str() != self.when,
            // What the other files alone would say is unknown.
            (true, true) => true,
        }
    }

    /// Whether systemd runs it at `time`, with a file only if it needs one.
    fn runs(&self, packaged: &str, time: &Calendar) -> bool {
        let own = match &self.own {
            Own::Time(own) => own == time && self.carries,
            _ => false,
        };
        self.when == time.as_str()
            && match self.needs(packaged, time) {
                true => own,
                false => !self.timed(),
            }
    }
}

/// Zino's drop-in for one timer.
pub fn own_file(timer: &str) -> String {
    format!("{DIRECTORY}/{timer}.d/{OWN_NAME}")
}

/// One disk and its timer for one of the tests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disk {
    /// In [`DISKS`].
    pub name: String,
    /// Its members of the pool; empty if it is in none.
    pub guids: Vec<String>,
    pub timer: Timer,
    /// systemd still shows a failed run. An ended schedule must not leave that behind.
    pub failed: bool,
}

impl Disk {
    pub fn on(&self) -> bool {
        self.timer.on()
    }

    pub fn off(&self) -> bool {
        self.timer.off()
    }

    /// Its date in words.
    pub fn when(&self) -> &str {
        calendar(&self.timer.when)
    }

    /// Nothing of a schedule is left.
    pub fn clean(&self) -> bool {
        self.off() && !self.failed && !self.timer.timed()
    }
}

/// The time in Zino's file for a timer; without one there is no file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnFile {
    pub timer: String,
    pub before: Option<Calendar>,
    pub after: Option<Calendar>,
}

impl OwnFile {
    pub fn text(time: Option<&Calendar>) -> Option<String> {
        time.map(write)
    }

    /// The change that takes this one back.
    pub fn undo(self) -> Self {
        Self {
            before: self.after,
            after: self.before,
            ..self
        }
    }
}

/// Whose self-tests a request is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Whose {
    /// The disks of a pool.
    Pool(String),
    /// A disk that has timers of Zino, but is gone or in no pool any more.
    Former(String),
}

pub struct Readings {
    pub members: Members,
    pub host: Host,
    /// The answer to [`query`].
    pub units: Run,
}

/// What must be read before the timers: the disks of the pools name them.
#[derive(Debug, Clone)]
pub struct Members(Result<BTreeMap<String, Vec<(String, String)>>, ReadError>);

impl Default for Members {
    fn default() -> Self {
        Self(Err(ReadError::Unavailable))
    }
}

impl Members {
    pub fn read(status: &Run) -> Self {
        let topology = pool_status(status.capture(), None);
        Self::new(topology.as_ref().map_err(|error| *error))
    }

    pub fn new(status: Result<&Topology, ReadError>) -> Self {
        Self(status.map(|topology| {
            let pools = topology.pools.iter();
            pools
                .map(|(name, root)| (name.clone(), root.open_disks()))
                .collect()
        }))
    }

    /// The device nodes of every disk that ZFS has open.
    pub fn paths(&self) -> Vec<String> {
        let all = self.0.iter().flat_map(BTreeMap::values).flatten();
        all.map(|(_, path)| path.clone()).collect()
    }
}

/// Every unit whose state counts for a plan.
pub fn query(members: &Members, host: &Host) -> Query {
    let (used, none) = (enabled(host), BTreeSet::new());
    let disks = members.0.iter().flat_map(BTreeMap::values).flatten();
    let mut names: BTreeSet<_> = disks
        .filter_map(|(_, path)| name(host, [&used, &none], path))
        .collect();
    names.extend(used);
    let timers = names
        .iter()
        .flat_map(|name| TESTS.map(|test| test.unit(name, "timer")));
    Query::SelfTestUnits(timers.collect())
}

/// The disks with an enabled timer or a time of their own.
fn enabled(host: &Host) -> BTreeSet<String> {
    let timers = host.enabled.iter().flatten().map(String::as_str);
    let timers = timers.chain(host.own.iter().flat_map(timed));
    let disks = timers.flat_map(|timer| TESTS.map(|test| test.disk(timer)));
    disks.flatten().collect()
}

/// The timers with a time in a file of Zino.
fn timed(own: &BTreeMap<String, Own>) -> impl Iterator<Item = &str> {
    let own = own.iter().filter(|(_, own)| matches!(own, Own::Time(_)));
    own.map(|(timer, _)| timer.as_str())
}

/// The name for the disk behind a device node. One that is `used` by a timer stays, and one of the
/// first set comes before one of the second.
fn name(host: &Host, used: [&BTreeSet<String>; 2], path: &str) -> Option<String> {
    let node = host.nodes.get(path)?;
    let names = host.names.iter().flatten();
    let own = names.filter(|(name, of)| *of == node && valid_disk_name(name));
    let best = own.min_by_key(|(name, _)| (used.map(|used| !used.contains(*name)), rank(name)))?;
    Some(best.0.clone())
}

/// Everything that Zino set up for one of the tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub test: Test,
    /// As in [`Test::units`].
    pub files: [FileState; 2],
    /// By pool, every disk that is there, with or without a timer.
    pub pools: BTreeMap<String, Vec<Disk>>,
    /// GUIDs of members without a name that Zino can use.
    pub nameless: BTreeMap<String, Vec<String>>,
    /// Disks with a schedule or the rest of one that are in no pool, and whether each is there.
    pub former: Vec<(Disk, bool)>,
    /// Timers of this test that belong to no such disk. Their files must stay.
    pub strange: usize,
}

impl State {
    pub fn disks(&self) -> impl Iterator<Item = &Disk> {
        let pools = self.pools.values().flatten();
        pools.chain(self.former.iter().map(|(disk, _)| disk))
    }

    /// The disks that a request is about, if they are there.
    pub fn of(&self, whose: &Whose) -> Option<Vec<&Disk>> {
        match whose {
            Whose::Pool(pool) => Some(self.pools.get(pool)?.iter().collect()),
            Whose::Former(name) => {
                let mut former = self.former.iter().map(|(disk, _)| disk);
                Some(vec![former.find(|disk| disk.name == *name)?])
            }
        }
    }

    /// Whether any timer needs the files.
    pub fn any(&self) -> bool {
        self.strange > 0 || self.disks().any(|disk| !disk.off())
    }

    /// Unit files that no timer needs, as a helper that was killed leaves them.
    pub fn left_over(&self) -> bool {
        let own = |file: &FileState| matches!(file, FileState::Current | FileState::Former(_));
        !self.any() && self.files.iter().any(own)
    }
}

impl Readings {
    pub fn state(&self, test: Test) -> Result<State, ReadError> {
        let host = &self.host;
        let members = self.members.0.as_ref().map_err(|error| *error)?;
        let on = host.enabled.as_ref().map_err(|error| *error)?;
        let own = host.own.as_ref().map_err(|error| *error)?;
        let names = host.names.as_ref().map_err(|error| *error)?;
        let shown = units(text(&self.units)?);
        let failed = |unit: &Unit<'_>| unit.get("ActiveState") == "failed";
        let disk = |name: String, guids| {
            let (id, service) = (test.unit(&name, "timer"), test.unit(&name, "service"));
            let file = own.get(&id).cloned().unwrap_or_default();
            Disk {
                timer: Timer::new(&id, on.contains(&id), file, shown.get(id.as_str())),
                failed: shown.get(service.as_str()).is_some_and(failed),
                guids,
                name,
            }
        };
        let mut files = [FileState::Absent; 2];
        for (state, unit) in files.iter_mut().zip(test.units()) {
            let found = host.units.get(unit.name);
            let found = found.map(|text| text.as_deref().map_err(|error| *error));
            *state = unit.state(found.transpose()?);
        }

        // Also what `disable` left active, or a test that failed, without its link.
        let loaded = shown.iter().filter(|(id, unit)| {
            let timer = id.ends_with(".timer") && unit.active();
            timer || id.ends_with(".service") && failed(unit)
        });
        let timers: BTreeSet<_> = loaded
            .map(|(id, _)| *id)
            .chain(on.iter().map(String::as_str))
            .collect();
        let used = |test: Test| -> BTreeSet<_> {
            let used = timers.iter().copied().chain(timed(own));
            used.filter_map(|unit| test.disk(unit)).collect()
        };
        // Both schedules name a disk alike, unless one of them has another name already.
        let (used, others) = (used(test), used(test.other()));

        let mut pools = BTreeMap::new();
        let mut nameless: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (pool, disks) in members {
            let mut found: Vec<Disk> = Vec::new();
            for (guid, path) in disks {
                let Some(name) = name(host, [&used, &others], path) else {
                    let without = nameless.entry(pool.clone()).or_default();
                    without.push(guid.clone());
                    continue;
                };
                match found.iter_mut().find(|disk| disk.name == name) {
                    // Two partitions of one disk.
                    Some(disk) => disk.guids.push(guid.clone()),
                    None => found.push(disk(name, vec![guid.clone()])),
                }
            }
            found.sort_by(|a, b| a.name.cmp(&b.name));
            pools.insert(pool.clone(), found);
        }
        let in_pools: BTreeSet<_> = pools.values().flatten().map(|disk| &disk.name).collect();
        let former = used.iter().filter(|name| !in_pools.contains(name));
        let former = former.map(|name| (disk(name.clone(), Vec::new()), names.contains_key(name)));
        Ok(State {
            files,
            former: former.collect(),
            nameless,
            strange: timers
                .iter()
                .filter(|unit| unit.starts_with(&test.prefix()) && test.disk(unit).is_none())
                .count(),
            test,
            pools,
        })
    }

    /// Whether systemd has read Zino's files for the timers of `disks`.
    pub fn loaded(&self, test: Test, disks: &[Disk]) -> bool {
        let Ok(shown) = text(&self.units).map(units) else {
            return false;
        };
        let [_, file] = test.units();
        disks.iter().all(|disk| {
            let unit = shown.get(test.unit(&disk.name, "timer").as_str());
            unit.is_some_and(|unit| {
                unit.get("LoadState") == "loaded"
                    && unit.get("FragmentPath") == file.path
                    && unit.get("NeedDaemonReload") == "no"
            })
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelfTestPlan {
    pub test: Test,
    pub whose: Whose,
    /// Without one the test goes off.
    pub time: Option<Calendar>,
    /// The disks whose timers change, as they are now.
    pub disks: Vec<Disk>,
    /// As in [`Test::units`].
    pub files: [FileState; 2],
    /// Afterwards no timer needs the files.
    pub last: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Not imported, or no such disk.
    Unknown,
    /// Someone changed one of the unit files by hand.
    Foreign,
    /// Someone changed Zino's file with the time of a timer by hand.
    ForeignTime,
    /// No disk to test, so the files would serve nobody.
    NoDisk,
    Unchanged,
}

impl SelfTestPlan {
    /// `members` are the GUIDs of the disks to switch on. Off always means every disk.
    pub fn inspect(
        state: &State,
        whose: &Whose,
        time: Option<Calendar>,
        members: &[String],
    ) -> Result<Self, Refused> {
        let on = time.is_some();
        let possible = match whose {
            Whose::Pool(pool) => valid_pool_name(pool),
            // Nobody can switch on a disk that is in no pool.
            Whose::Former(_) => !on,
        };
        let disks = state.of(whose).filter(|_| possible);
        let disks = disks.ok_or(Refused::Unknown)?;
        if on && state.files.contains(&FileState::Foreign) {
            return Err(Refused::Foreign);
        }
        let known = |guid: &String| disks.iter().any(|disk| disk.guids.contains(guid));
        if !members.iter().all(known) {
            return Err(Refused::Unknown);
        }
        let packaged = state.test.date();
        let changes = |disk: &&&Disk| match &time {
            Some(time) => {
                !(disk.on() && disk.timer.runs(packaged, time))
                    && disk.guids.iter().any(|guid| members.contains(guid))
            }
            None => !disk.clean(),
        };
        // One disk can belong to two pools through its partitions.
        let kept = |disk: &Disk| !disk.off() && !disks.iter().any(|own| own.name == disk.name);
        let plan = Self {
            test: state.test,
            whose: whose.clone(),
            disks: disks
                .iter()
                .filter(changes)
                .map(|disk| (*disk).clone())
                .collect(),
            files: state.files,
            last: !on && state.strange == 0 && !state.disks().any(kept),
            time,
        };
        let foreign = |disk: &Disk| {
            let needs = |time| disk.timer.needs(packaged, time);
            disk.timer.own == Own::Foreign && plan.time.as_ref().is_some_and(needs)
        };
        if plan.disks.iter().any(foreign) {
            return Err(Refused::ForeignTime);
        }
        if on && plan.disks.is_empty() && !state.any() {
            return Err(Refused::NoDisk);
        }
        match plan.disks.is_empty() && plan.writes().is_empty() {
            true => Err(Refused::Unchanged),
            false => Ok(plan),
        }
    }

    pub fn on(&self) -> bool {
        self.time.is_some()
    }

    /// The members that a request to switch on names.
    pub fn members(&self) -> Vec<String> {
        let disks = self.disks.iter().filter(|_| self.on());
        disks.flat_map(|disk| disk.guids.clone()).collect()
    }

    /// Which files change, by their place in [`Test::units`], and into what. One that somebody
    /// changed by hand stays.
    pub fn writes(&self) -> Vec<(usize, FileState)> {
        let files = self.files.iter().enumerate();
        let changed = files.filter_map(|(index, state)| match (self.on(), state) {
            (true, FileState::Absent | FileState::Former(_)) => Some((index, FileState::Current)),
            (false, FileState::Current | FileState::Former(_)) if self.last => {
                Some((index, FileState::Absent))
            }
            _ => None,
        });
        changed.collect()
    }

    /// Zino's file for the timer of each of these disks, as it is and as it has to be. One that
    /// somebody changed by hand is not listed.
    pub fn own_files(&self, disks: &[Disk]) -> Vec<OwnFile> {
        let disks = disks.iter().filter(|disk| disk.timer.own != Own::Foreign);
        let files = disks.map(|disk| {
            let needs = |time: &&Calendar| disk.timer.needs(self.test.date(), time);
            OwnFile {
                timer: self.test.unit(&disk.name, "timer"),
                before: match &disk.timer.own {
                    Own::Time(time) => Some(time.clone()),
                    _ => None,
                },
                after: self.time.as_ref().filter(needs).cloned(),
            }
        });
        files.collect()
    }

    /// The disks whose timer is not on yet.
    pub fn starts(&self) -> Vec<Disk> {
        let disks = self.disks.iter().filter(|disk| !disk.on());
        disks.cloned().collect()
    }

    /// Whether systemd has to read files again.
    pub fn reloads(&self) -> bool {
        let timed = |disk: &Disk| disk.timer.timed();
        self.on() || !self.writes().is_empty() || self.disks.iter().any(timed)
    }

    /// Whether systemd has the time of the plan for its disks.
    pub fn timed(&self, now: &State) -> bool {
        self.disks.iter().all(|disk| {
            let found = now.disks().find(|found| found.name == disk.name);
            found.is_some_and(|found| self.at(found))
        })
    }

    fn at(&self, disk: &Disk) -> bool {
        let runs = |time| disk.timer.runs(self.test.date(), time);
        self.time.as_ref().is_none_or(runs)
    }

    /// `systemctl` with one verb for the timers of `disks`.
    pub fn switch(&self, on: bool, disks: &[Disk]) -> Vec<String> {
        let verb = if on { "enable" } else { "disable" };
        let fixed = [verb, "--now", "--"].map(str::to_owned).into_iter();
        let timers = disks.iter().map(|disk| self.test.unit(&disk.name, "timer"));
        fixed.chain(timers).collect()
    }

    /// Forget failed runs, so that an ended schedule leaves nothing red behind.
    pub fn forget(&self) -> Vec<String> {
        let fixed = ["reset-failed", "--"].map(str::to_owned).into_iter();
        let disks = self.disks.iter();
        let services = disks.map(|disk| self.test.unit(&disk.name, "service"));
        fixed.chain(services).collect()
    }

    /// The commands to read, in the order in which they run. A shell takes them as they are.
    pub fn lines(&self) -> Vec<String> {
        let quoted = |arg: String| match arg.contains('\\') {
            true => format!("'{arg}'"),
            false => arg,
        };
        let command = |args: Vec<String>| {
            let args: Vec<_> = args.into_iter().map(quoted).collect();
            format!("{SYSTEMCTL} {}", args.join(" "))
        };
        let reload = command(vec!["daemon-reload".into()]);
        let disks = match self.on() {
            true => self.starts(),
            false => self.disks.clone(),
        };
        let switch = (!disks.is_empty()).then(|| command(self.switch(self.on(), &disks)));
        if self.on() {
            return std::iter::once(reload).chain(switch).collect();
        }
        let forget = switch.is_some().then(|| command(self.forget()));
        let reload = self.reloads().then_some(reload);
        switch.into_iter().chain(forget).chain(reload).collect()
    }

    /// The disks of the plan whose timers are not as wanted.
    pub fn undone(&self, now: &State) -> Vec<Disk> {
        let done = |disk: &&Disk| {
            let found = now.disks().find(|found| found.name == disk.name);
            match self.on() {
                true => found.is_some_and(|disk| disk.on() && self.at(disk)),
                false => found.is_none_or(Disk::off),
            }
        };
        let left = self.disks.iter().filter(|disk| !done(disk));
        left.cloned().collect()
    }

    /// Nothing of the schedule is left to clean up.
    pub fn cleaned(&self, now: &State) -> bool {
        let own = |disk: &&Disk| self.disks.iter().any(|own| own.name == disk.name);
        let mut files = self.writes().into_iter();
        files.all(|(index, state)| now.files[index] == state)
            && now.disks().filter(own).all(Disk::clean)
    }
}

#[cfg(test)]
mod tests {
    use super::Test::{Long, Short};
    use super::*;

    const RED: &str = "ata-WDC_WD80EFAX-68_VAG1";
    const BLUE: &str = "ata-WDC_WD80EFAX-68_VAG2";

    /// `tank` with two disks and `big b` with one, none with a timer.
    fn readings() -> Readings {
        let member = |guid: &str, path: &str| (guid.to_owned(), path.to_owned());
        let pools = [
            ("big b", vec![member("3", "/dev/sdc1")]),
            (
                "tank",
                vec![member("1", "/dev/sda1"), member("2", "/dev/sdb1")],
            ),
        ];
        let pools = pools.map(|(name, disks)| (name.to_owned(), disks));
        let names = [
            (RED, "sda"),
            ("wwn-0x5000cca2", "sda"),
            (BLUE, "sdb"),
            ("scsi-0QEMU_x", "sdc"),
        ];
        let nodes = ["sda", "sdb", "sdc"].map(|disk| (format!("/dev/{disk}1"), disk.into()));
        Readings {
            members: Members(Ok(pools.into())),
            host: Host {
                names: Ok(names.map(|(name, disk)| (name.into(), disk.into())).into()),
                nodes: nodes.into(),
                ..Host::empty()
            },
            units: shown(""),
        }
    }

    fn shown(units: &str) -> Run {
        Run::Success {
            stdout: units.into(),
            stderr: Vec::new(),
        }
    }

    impl Readings {
        fn written(mut self) -> Self {
            let texts = UNITS
                .iter()
                .flatten()
                .map(|unit| (unit.name, Ok(unit.texts[0].into())));
            self.host.units = texts.collect();
            self
        }

        /// The timers of both tests of these disks are enabled and active.
        fn on(self, disks: &[&str]) -> Self {
            self.only(&TESTS, disks)
        }

        fn only(mut self, tests: &[Test], disks: &[&str]) -> Self {
            let mut enabled = BTreeSet::new();
            let mut units = Vec::new();
            for test in tests {
                for disk in disks {
                    let (id, [_, file]) = (test.unit(disk, "timer"), test.units());
                    let (path, date) = (file.path, test.date());
                    units.push(format!("Id={id}\nLoadState=loaded\nActiveState=active\nFragmentPath={path}\nNeedDaemonReload=no\nTimersCalendar={{ OnCalendar={date} ; next_elapse=@9 }}\n"));
                    enabled.insert(id);
                }
            }
            self.units = shown(&units.join("\n"));
            self.host.enabled = Ok(enabled);
            self.written()
        }
    }

    fn pool() -> Whose {
        Whose::Pool("tank".into())
    }

    fn members(guids: &[&str]) -> Vec<String> {
        guids.iter().map(|guid| (*guid).to_owned()).collect()
    }

    fn time(text: &str) -> Calendar {
        Calendar::parse(text).unwrap()
    }

    /// The date of Zino's unit file, or off.
    fn wanted(test: Test, on: bool) -> Option<Calendar> {
        on.then(|| time(test.date()))
    }

    /// For the long test, unless a name says otherwise.
    fn plan(readings: &Readings, on: bool, guids: &[&str]) -> Result<SelfTestPlan, Refused> {
        plan_of(Long, readings, on, guids)
    }

    fn plan_of(
        test: Test,
        readings: &Readings,
        on: bool,
        guids: &[&str],
    ) -> Result<SelfTestPlan, Refused> {
        let state = readings.state(test).unwrap();
        SelfTestPlan::inspect(&state, &pool(), wanted(test, on), &members(guids))
    }

    fn names(disks: &[Disk]) -> Vec<&str> {
        disks.iter().map(|disk| disk.name.as_str()).collect()
    }

    /// The guest compares more names with `systemd-escape`.
    #[test]
    fn an_instance_gives_its_name_back() {
        for (name, escaped) in [
            (RED, r"ata\x2dWDC_WD80EFAX\x2d68_VAG1"),
            ("usb-A_B:0:0", r"usb\x2dA_B:0:0"),
            (".hidden.x", r"\x2ehidden.x"),
            ("a+b=c@d", r"a\x2bb\x3dc\x40d"),
        ] {
            assert_eq!(escape(name), escaped);
            assert_eq!(unescape(escaped).as_deref(), Some(name));
            for test in TESTS {
                let unit = test.unit(name, "service");
                assert_eq!(test.disk(&unit).as_deref(), Some(name));
                assert_eq!(test.other().disk(&unit), None);
            }
        }
        for strange in [
            "zino-selftest-short@ata-x.timer",
            r"zino-selftest-short@a\x2.timer",
            r"zino-selftest-short@a\x+d.timer",
            r"zino-selftest-short@a\x61.timer",
            r"zino-selftest-short@a\x20b.timer",
            r"zino-selftest-short@a\x2fb.timer",
            "zino-selftest-short@é.timer",
            "zino-selftest-short@.timer",
            "zino-selftest-other@a.timer",
            "zino-selftest-short@a.socket",
            "zfs-scrub-weekly@tank.timer",
        ] {
            assert_eq!(
                TESTS.map(|test| test.disk(strange)),
                [None, None],
                "{strange}"
            );
        }
    }

    #[test]
    fn a_unit_takes_only_plain_names() {
        for name in [
            "", ".", "..", "a b", "a/b", "a%b", "a$b", "a\\b", "a\nb", "é", "a;b", "a\"b",
        ] {
            assert!(!valid_disk_name(name), "{name:?}");
        }
        assert!(valid_disk_name("a...b"));
        // systemd takes 255 characters, and each `-` needs four.
        assert!(valid_disk_name(&"a".repeat(227)));
        assert!(!valid_disk_name(&"a".repeat(228)));
        assert!(!valid_disk_name(&"-".repeat(57)));
    }

    #[test]
    fn a_disk_gets_the_name_that_tells_most_and_keeps_it() {
        let mut readings = readings();
        let state = readings.state(Long).unwrap();
        assert_eq!(names(&state.pools["tank"]), [RED, BLUE]);
        assert_eq!(names(&state.pools["big b"]), ["scsi-0QEMU_x"]);
        // A number says less than model and serial number.
        assert!(rank("nvme-Samsung_990_X") < rank("nvme-eui.0025385b21404b9c"));
        assert!(rank("ata-X") < rank("wwn-0x5"));

        readings = readings.on(&["wwn-0x5000cca2"]);
        let state = readings.state(Long).unwrap();
        assert_eq!(names(&state.pools["tank"]), [BLUE, "wwn-0x5000cca2"]);
        assert!(state.former.is_empty());

        // Without a name that a unit can hold, the disk stays out.
        let names = readings.host.names.as_mut().unwrap();
        names.retain(|_, disk| disk != "sdb");
        names.insert("ata-B\u{e9}ta".into(), "sdb".into());
        let state = readings.state(Long).unwrap();
        assert_eq!(state.nameless["tank"], ["2"]);
    }

    #[test]
    fn the_query_names_every_disk_of_a_pool_or_with_a_timer() {
        let readings = readings().on(&["wwn-0x5000cca2", "ata-GONE"]);
        let paths = ["/dev/sdc1", "/dev/sda1", "/dev/sdb1"];
        assert_eq!(readings.members.paths(), paths);
        let disks = ["wwn-0x5000cca2", "ata-GONE", BLUE, "scsi-0QEMU_x"];
        let expected: BTreeSet<_> = disks
            .iter()
            .flat_map(|d| TESTS.map(|test| test.unit(d, "timer")))
            .collect();
        let Query::SelfTestUnits(asked) = query(&readings.members, &readings.host) else {
            panic!()
        };
        assert_eq!(asked.into_iter().collect::<BTreeSet<_>>(), expected);
    }

    #[test]
    fn only_running_timers_and_failed_tests_of_zino_count() {
        let mut readings = readings();
        let [timer, service] = ["timer", "service"].map(|suffix| Long.unit("ata-GONE", suffix));
        readings.units = shown(&format!(
            "Id={timer}\nActiveState=inactive\n\nId={service}\nActiveState=inactive\n\n\
             Id=other.service\nActiveState=failed\n\nId=other.timer\nActiveState=active\n"
        ));
        let state = readings.state(Long).unwrap();
        assert_eq!((state.former.len(), state.strange), (0, 0));

        // A timer that names no disk still needs the files.
        let strange = "Id=zino-selftest-short@a-b.timer\nActiveState=active\n";
        readings.units = shown(strange);
        let readings = readings.written();
        let state = readings.state(Short).unwrap();
        assert!(state.any() && !state.left_over());
        assert!(readings.state(Long).unwrap().left_over());
    }

    #[test]
    fn a_first_schedule_writes_the_files_and_the_last_one_takes_them_away() {
        let on = plan(&readings(), true, &["1", "2"]).unwrap();
        assert_eq!(names(&on.disks), [RED, BLUE]);
        let writes = [0, 1].map(|unit| (unit, FileState::Current));
        assert_eq!(on.writes(), writes);
        let timers = [RED, BLUE].map(|disk| format!("'{}'", Long.unit(disk, "timer")));
        let enable = format!("/usr/bin/systemctl enable --now -- {}", timers.join(" "));
        assert_eq!(on.lines(), ["/usr/bin/systemctl daemon-reload", &enable]);

        let both = readings().on(&[RED, BLUE]);
        assert_eq!(plan(&both, true, &["1", "2"]), Err(Refused::Unchanged));
        let off = plan(&both, false, &[]).unwrap();
        assert!(off.last && off.members().is_empty());
        assert_eq!(off.writes(), [0, 1].map(|unit| (unit, FileState::Absent)));
        let lines = off.lines();
        assert!(lines[0].starts_with("/usr/bin/systemctl disable --now -- 'zino-selftest-long@"));
        assert!(lines[1].starts_with("/usr/bin/systemctl reset-failed -- 'zino-selftest-long@"));
        assert_eq!(
            (lines.len(), lines[2].as_str()),
            (3, "/usr/bin/systemctl daemon-reload")
        );

        // Another pool still needs them.
        let more = readings().on(&[RED, BLUE, "scsi-0QEMU_x"]);
        let off = plan(&more, false, &[]).unwrap();
        assert_eq!(
            (off.last, off.writes(), off.lines().len()),
            (false, vec![], 2)
        );
        // So does a timer that somebody enabled by hand.
        let mut strange = readings().on(&[RED]);
        let timers = strange.host.enabled.as_mut().unwrap();
        timers.insert("zino-selftest-long@a-b.timer".into());
        assert!(!plan(&strange, false, &[]).unwrap().last);
    }

    #[test]
    fn only_chosen_disks_that_are_there_are_switched_on() {
        assert_eq!(
            names(&plan(&readings(), true, &["2"]).unwrap().disks),
            [BLUE]
        );
        let one = readings().on(&[RED]);
        let rest = plan(&one, true, &["1", "2"]).unwrap();
        assert_eq!((names(&rest.disks), rest.writes()), (vec![BLUE], vec![]));
        for guid in ["3", "9", ""] {
            assert_eq!(plan(&readings(), true, &[guid]), Err(Refused::Unknown));
        }
        // Files alone would serve nobody.
        assert_eq!(plan(&readings(), true, &[]), Err(Refused::NoDisk));
        let mut state = readings().state(Long).unwrap();
        let disks = state.pools["tank"].clone();
        state.pools.insert("-a".into(), disks);
        for whose in [
            Whose::Pool("gone".into()),
            Whose::Pool("-a".into()),
            Whose::Former(RED.into()),
            Whose::Former("../sda".into()),
        ] {
            for on in [true, false] {
                let refused = SelfTestPlan::inspect(&state, &whose, wanted(Long, on), &[]);
                assert_eq!(refused, Err(Refused::Unknown), "{whose:?}");
            }
        }
    }

    #[test]
    fn a_file_that_someone_changed_stays() {
        let mut readings = readings().on(&[RED]);
        let [service, _] = Long.units();
        let changed = format!("{}Nice=5\n", service.texts[0]);
        readings.host.units.insert(service.name, Ok(changed));
        assert_eq!(plan(&readings, true, &["2"]), Err(Refused::Foreign));
        // The timers can still go off.
        let off = plan(&readings, false, &[]).unwrap();
        assert_eq!(off.writes(), [(1, FileState::Absent)]);
        // The other test has files of its own.
        assert!(plan_of(Short, &readings, true, &["2"]).is_ok());

        let unreadable = Err(ReadError::Denied);
        readings.host.units.insert(service.name, unreadable);
        assert_eq!(readings.state(Long), Err(ReadError::Denied));
        assert!(readings.state(Short).is_ok());
    }

    /// Nothing but a reviewed change replaces it, and it does not count as changed by hand.
    #[test]
    fn a_text_of_a_former_release_is_known() {
        let unit = UnitFile {
            name: "x",
            path: "/x",
            texts: &["now", "before", "first"],
        };
        for (found, state) in [
            (None, FileState::Absent),
            (Some("now"), FileState::Current),
            (Some("before"), FileState::Former(1)),
            (Some("first"), FileState::Former(2)),
            (Some("now "), FileState::Foreign),
            (Some(""), FileState::Foreign),
        ] {
            assert_eq!(unit.state(found), state);
            let restored = found.filter(|_| state != FileState::Foreign);
            assert_eq!(unit.text(state), restored);
        }

        let mut state = readings().on(&[RED, BLUE]).state(Long).unwrap();
        state.files[1] = FileState::Former(1);
        let inspect =
            |on| SelfTestPlan::inspect(&state, &pool(), wanted(Long, on), &members(&["1", "2"]));
        let plan = inspect(true).unwrap();
        assert_eq!(plan.writes(), [(1, FileState::Current)]);
        assert_eq!(plan.lines(), ["/usr/bin/systemctl daemon-reload"]);
        assert_eq!(inspect(false).unwrap().writes()[1], (1, FileState::Absent));
    }

    #[test]
    fn a_disk_that_left_its_pool_keeps_its_schedule_until_someone_ends_it() {
        let mut readings = readings().on(&[RED, BLUE]);
        let members = readings.members.0.as_mut().unwrap();
        members.get_mut("tank").unwrap().remove(1);
        let mut state = readings.state(Long).unwrap();
        assert_eq!(names(&state.pools["tank"]), [RED]);
        let there = |state: &State| {
            let former = state.former.iter();
            former
                .map(|(disk, there)| (disk.name.clone(), *there))
                .collect::<Vec<_>>()
        };
        assert_eq!(there(&state), [(BLUE.into(), true)]);
        readings.host.names.as_mut().unwrap().remove(BLUE);
        state = readings.state(Long).unwrap();
        assert_eq!(there(&state), [(BLUE.into(), false)]);

        let gone = Whose::Former(BLUE.into());
        let off = SelfTestPlan::inspect(&state, &gone, None, &[]).unwrap();
        assert_eq!((names(&off.disks), off.last), (vec![BLUE], false));
        // Nobody can switch on a disk that is in no pool.
        let on = SelfTestPlan::inspect(&state, &gone, wanted(Long, true), &[]);
        assert_eq!(on, Err(Refused::Unknown));
    }

    /// Whatever a helper leaves that was killed shows, and "off" finds it again.
    #[test]
    fn the_rest_of_a_schedule_shows() {
        // The files alone.
        let files = readings().written();
        assert!(files.state(Long).unwrap().left_over());
        let off = plan(&files, false, &[]).unwrap();
        assert_eq!((off.disks.len(), off.writes().len()), (0, 2));
        assert!(!readings().state(Long).unwrap().left_over());

        // A failed run without a timer, also of a disk that is gone.
        let mut failed = readings();
        let services = [RED, "ata-GONE"].map(|disk| {
            let service = Long.unit(disk, "service");
            format!("Id={service}\nActiveState=failed\n")
        });
        failed.units = shown(&services.join("\n"));
        let state = failed.state(Long).unwrap();
        let red = &state.pools["tank"][0];
        assert!(red.failed && red.off() && !red.clean() && !state.any());
        assert_eq!(state.former[0].0.name, "ata-GONE");
        let off = plan(&failed, false, &[]).unwrap();
        assert_eq!((names(&off.disks), off.last), (vec![RED], true));
        assert!(!off.cleaned(&state) && off.undone(&state).is_empty());

        // A timer that is active, but no longer enabled.
        let mut half = readings().on(&[RED]);
        half.host.enabled = Ok(BTreeSet::new());
        let state = half.state(Long).unwrap();
        assert!(state.any() && !state.left_over());
        let off = plan(&half, false, &[]).unwrap();
        assert_eq!(names(&off.undone(&state)), [RED]);
        let on = plan(&half, true, &["1"]).unwrap();
        assert_eq!(names(&on.disks), [RED]);
    }

    #[test]
    fn a_timer_starts_only_from_zinos_own_file() {
        let readings = readings().only(&[Long], &[RED]);
        let disks = readings.state(Long).unwrap().pools["tank"].clone();
        assert!(readings.loaded(Long, &disks[..1]));
        assert!(!readings.loaded(Long, &disks));
        let Run::Success { stdout, .. } = &readings.units else {
            panic!()
        };
        let text = String::from_utf8(stdout.clone()).unwrap();
        for (own, other) in [
            ("LoadState=loaded", "LoadState=masked"),
            ("FragmentPath=/etc/", "FragmentPath=/run/"),
            ("NeedDaemonReload=no", "NeedDaemonReload=yes"),
        ] {
            let other = Readings {
                units: shown(&text.replacen(own, other, 1)),
                members: readings.members.clone(),
                host: readings.host.clone(),
            };
            assert!(!other.loaded(Long, &disks[..1]), "{own}");
        }
    }

    #[test]
    fn nobody_plans_with_a_host_that_nobody_could_read() {
        let unread = Host::unread();
        assert!(unread.enabled.is_err() && unread.own.is_err() && unread.names.is_err());
    }

    #[test]
    fn a_failed_reading_plans_nothing() {
        let mut broken = readings();
        broken.members = Members::default();
        assert_eq!(broken.state(Long), Err(ReadError::Unavailable));
        let Host { enabled, names, .. } = Host::unread();
        let mut broken = readings();
        broken.host.enabled = enabled;
        assert_eq!(broken.state(Long), Err(ReadError::CommandFailed));
        let mut broken = readings();
        broken.host.names = names;
        assert_eq!(broken.state(Long), Err(ReadError::CommandFailed));
        let mut broken = readings();
        broken.units = Run::Error(ReadError::TimedOut);
        assert_eq!(broken.state(Long), Err(ReadError::TimedOut));
    }

    const LONG: &str = "Sat *-*-* 03:00:00";

    /// RED and BLUE are on. The long timer of RED has these lines instead, and Zino's file `own`.
    fn changed(date: &str, drop_ins: &str, own: Own) -> Readings {
        let mut readings = readings().on(&[RED, BLUE]);
        let long = Long.unit(RED, "timer");
        let Run::Success { stdout, .. } = &readings.units else {
            panic!()
        };
        let text = String::from_utf8(stdout.clone()).unwrap();
        let blocks = text.split("\n\n").map(|block| match block.contains(&long) {
            true => format!(
                "{}\nDropInPaths={drop_ins}",
                block.trim_end().replace(Long.date(), date)
            ),
            false => block.to_owned(),
        });
        readings.units = shown(&blocks.collect::<Vec<_>>().join("\n\n"));
        readings.host.own = Ok([(long, own)].into());
        readings
    }

    fn at(readings: &Readings, long: &str) -> Result<SelfTestPlan, Refused> {
        let state = readings.state(Long).unwrap();
        SelfTestPlan::inspect(&state, &pool(), Some(time(long)), &members(&["1"]))
    }

    /// What Zino's file for each disk holds and has to hold.
    fn files(plan: &SelfTestPlan) -> Vec<[Option<String>; 2]> {
        let files = plan.own_files(&plan.disks).into_iter();
        let files = files.map(|file| [file.before, file.after].map(|time| time.map(Into::into)));
        files.collect()
    }

    fn change(before: Option<&str>, after: Option<&str>) -> [Option<String>; 2] {
        [before, after].map(|time| time.map(str::to_owned))
    }

    fn own(text: &str) -> Own {
        Own::Time(time(text))
    }

    fn mine() -> String {
        own_file(&Long.unit(RED, "timer"))
    }

    #[test]
    fn only_a_time_of_its_own_needs_a_file() {
        let first = at(&readings(), LONG).unwrap();
        assert_eq!(files(&first), [change(None, Some(LONG))]);
        // The timer is on, so only its file changes.
        let on = readings().on(&[RED]);
        assert_eq!(at(&on, Long.date()), Err(Refused::Unchanged));
        let other = at(&on, LONG).unwrap();
        assert_eq!(files(&other), [change(None, Some(LONG))]);
        assert!(other.starts().is_empty());
        assert_eq!(other.lines(), ["/usr/bin/systemctl daemon-reload"]);
        assert!(!other.timed(&on.state(Long).unwrap()));

        let timed = changed(LONG, &mine(), own(LONG));
        assert_eq!(at(&timed, LONG), Err(Refused::Unchanged));
        assert!(other.timed(&timed.state(Long).unwrap()));
        let back = at(&timed, Long.date()).unwrap();
        assert_eq!(files(&back), [change(Some(LONG), None)]);
        let off = plan(&timed, false, &[]).unwrap();
        assert_eq!(files(&off)[0], change(Some(LONG), None));
        assert!(off.reloads());
        let undo = off.own_files(&off.disks).remove(0).undo();
        assert_eq!((undo.before, undo.after), (None, Some(time(LONG))));
    }

    /// Zino switched both on together before each had a schedule of its own. The units are the same.
    #[test]
    fn each_test_goes_on_and_off_by_itself() {
        let both = readings().on(&[RED, BLUE]);
        for test in TESTS {
            let state = both.state(test).unwrap();
            assert!(
                state.pools["tank"]
                    .iter()
                    .all(|disk| disk.on() && disk.when() != "")
            );
            let off = plan_of(test, &both, false, &[]).unwrap();
            assert!(off.last && off.lines().len() == 3);
            assert!(!off.lines().concat().contains(&test.other().prefix()));
        }
        let one = readings().only(&[Short], &[RED, BLUE]);
        assert!(one.state(Long).unwrap().left_over());
        assert_eq!(plan_of(Short, &one, true, &["1"]), Err(Refused::Unchanged));
        assert_eq!(
            names(&plan(&one, true, &["1", "2"]).unwrap().disks),
            [RED, BLUE]
        );

        // Both name a disk alike.
        let other = readings().only(&[Short], &["wwn-0x5000cca2"]);
        let long = plan(&other, true, &["1"]).unwrap();
        assert_eq!(names(&long.disks), ["wwn-0x5000cca2"]);
        assert!(other.state(Long).unwrap().former.is_empty());
        // If they do not, each keeps its own.
        let mut two = readings().only(&[Short], &["wwn-0x5000cca2"]);
        two.host
            .enabled
            .as_mut()
            .unwrap()
            .insert(Long.unit(RED, "timer"));
        for (test, name) in [(Short, "wwn-0x5000cca2"), (Long, RED)] {
            let state = two.state(test).unwrap();
            assert!(names(&state.pools["tank"]).contains(&name) && state.former.is_empty());
        }
    }

    /// A helper that was killed between a file and `daemon-reload`.
    #[test]
    fn a_file_that_systemd_has_not_read_counts_as_unfinished() {
        for readings in [
            changed(Long.date(), "", own(LONG)),
            changed(LONG, &mine(), Own::None),
        ] {
            for long in [Long.date(), LONG] {
                assert!(at(&readings, long).is_ok(), "{long}");
            }
        }
        // Without a timer the file alone is left.
        let mut left = readings();
        left.host.own = Ok([
            (Long.unit("ata-GONE", "timer"), own(LONG)),
            ("zino-selftest-long@a-b.timer".into(), Own::Foreign),
        ]
        .into());
        assert!(left.state(Short).unwrap().former.is_empty());
        let state = left.state(Long).unwrap();
        let (gone, _) = &state.former[0];
        assert!(gone.off() && !gone.clean() && !state.any());
        let gone = Whose::Former(gone.name.clone());
        let off = SelfTestPlan::inspect(&state, &gone, None, &[]).unwrap();
        assert_eq!(files(&off), [change(Some(LONG), None)]);
        assert!(!off.cleaned(&state) && off.reloads());
    }

    #[test]
    fn files_of_others_stay_and_count() {
        // Zino's file comes after it and wins.
        let theirs = changed(LONG, "/etc/x.d/override.conf", Own::None);
        assert_eq!(at(&theirs, LONG), Err(Refused::Unchanged));
        let over = at(&theirs, Long.date()).unwrap();
        assert_eq!(files(&over), [change(None, Some(Long.date()))]);
        let both = format!("/etc/x.d/override.conf {}", mine());
        let both = changed(Long.date(), &both, own(Long.date()));
        assert_eq!(at(&both, Long.date()), Err(Refused::Unchanged));
        let disk = &both.state(Long).unwrap().pools["tank"][0];
        assert_eq!(disk.timer.files, ["/etc/x.d/override.conf"]);

        // Changed by hand: only its own time is possible, and it stays after "off".
        let foreign = changed(LONG, &mine(), Own::Foreign);
        assert_eq!(at(&foreign, LONG), Err(Refused::Unchanged));
        assert_eq!(at(&foreign, Long.date()), Err(Refused::ForeignTime));
        let off = plan(&foreign, false, &[]).unwrap();
        assert_eq!(
            (off.disks.len(), files(&off)),
            (2, vec![change(None, None)])
        );
        // The other test does not care.
        assert!(plan_of(Short, &foreign, false, &[]).is_ok());

        let mut unread = readings();
        unread.host.own = Err(ReadError::Denied);
        assert_eq!(unread.state(Long), Err(ReadError::Denied));
    }

    #[test]
    fn a_short_test_can_begin_while_a_long_one_runs() {
        let dates = |days: &[u64]| Dates {
            normal: Calendar::parse("daily").unwrap(),
            next: days
                .iter()
                .map(|hour| crate::calendar::Date {
                    shown: String::new(),
                    at: 1_000_000 + hour * 3600,
                })
                .collect(),
        };
        let long = dates(&[1000, 2000]);
        for (hour, meets) in [
            (998, false),
            (999, true),
            (1000, true),
            (1053, true),
            (1054, false),
            (2001, true),
        ] {
            assert_eq!(can_meet(&dates(&[100, hour]), &long), meets, "{hour}");
        }
        let mut close = dates(&[998]);
        assert!(!can_meet(&close, &long));
        close.next[0].at += 1;
        assert!(can_meet(&close, &long));
        // One of them never pauses long enough, even if the known dates end before the other.
        assert!(can_meet(&dates(&[1, 2, 3]), &long));
        assert!(can_meet(&long, &dates(&[1, 25, 49])));
        assert!(!can_meet(&dates(&[1]), &long));
    }
}
