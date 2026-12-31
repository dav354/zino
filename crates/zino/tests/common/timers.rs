//! The timers of one pool, Debian's cron job and its properties, as `systemctl` and `zfs` leave
//! them, and what systemd makes of a calendar expression.

use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;

use zino_core::format::rfc3339;
use zino_core::query::{Query, Run};
use zino_core::schedule::{CRON, Files};
use zino_core::zpool::ReadError;
use zino_system::own::TimerFiles;

/// Whether a timer is enabled and active.
pub type Switch = [bool; 2];

pub const ON: Switch = [true; 2];

/// What `systemctl show` says about one timer of OpenZFS, with `more` lines of a changed one.
pub fn timer(id: &str, [enabled, active]: Switch, more: &str) -> String {
    let calendar = match id.contains("-weekly@") {
        true => "Mon *-*-* 00:00:00",
        false => "*-*-01 00:00:00",
    };
    let more = match more {
        "" => format!(
            "LoadState=loaded\nFragmentPath=/usr/lib/systemd/system/zfs.timer\nDropInPaths=\nTimersCalendar={{ OnCalendar={calendar} ; next_elapse=@9 }}\n"
        ),
        more => more.into(),
    };
    format!(
        "Id={id}\nActiveState={}\nUnitFileState={}\n{more}",
        if active { "active" } else { "inactive" },
        if enabled { "enabled" } else { "disabled" },
    )
}

/// `/etc/systemd/system` as a directory of its own, and what systemd has read of it.
pub struct Units {
    pub dir: PathBuf,
    /// The date of each timer with a drop-in of Zino.
    loaded: BTreeMap<String, String>,
}

impl Default for Units {
    fn default() -> Self {
        Self::new()
    }
}

impl Units {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zino-units-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, Permissions::from_mode(0o755)).unwrap();
        Self {
            dir,
            loaded: BTreeMap::new(),
        }
    }

    pub fn files(&self) -> io::Result<TimerFiles> {
        TimerFiles::open(&self.dir, fs::metadata(&self.dir)?.uid())
    }

    pub fn own(&self, timer: &str) -> PathBuf {
        self.dir.join(format!("{timer}.d/zino.conf"))
    }

    /// `systemctl daemon-reload`.
    pub fn reload(&mut self) {
        self.loaded.clear();
        for entry in fs::read_dir(&self.dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let timer = name.trim_end_matches(".d");
            if let Ok(text) = fs::read_to_string(self.own(timer)) {
                let mut dates = text.lines().filter_map(|l| l.strip_prefix("OnCalendar="));
                let date = dates.next_back().unwrap_or_default();
                self.loaded.insert(timer.into(), date.into());
            }
        }
    }

    pub fn date(&self, timer: &str) -> Option<&str> {
        self.loaded.get(timer).map(String::as_str)
    }

    /// The lines of `systemctl show` for a timer that has a drop-in.
    pub fn show(&self, timer: &str) -> String {
        let lines = self.date(timer).map(|date| {
            format!(
                "LoadState=loaded\nFragmentPath=/usr/lib/systemd/system/zfs.timer\nDropInPaths=/etc/systemd/system/{timer}.d/zino.conf\nTimersCalendar={{ OnCalendar={date} ; next_elapse=@9 }}\n"
            )
        });
        lines.unwrap_or_default()
    }
}

impl Drop for Units {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

/// `systemd-analyze calendar` on a host in UTC, for one weekday, one date with `*` and ranges, and
/// one time. `None` for any other query.
pub fn calendar(query: &Query) -> Option<Run> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let (calendar, since, count) = match query {
        Query::Calendar(calendar) => (calendar, now.as_secs(), 3),
        Query::CalendarAhead(calendar) => (calendar, now.as_secs(), 60),
        Query::CalendarSince { calendar, since } => {
            let since = since.trim_start_matches("--base-time=@");
            (calendar, since.parse().unwrap(), 1)
        }
        _ => return None,
    };
    let text = match calendar.as_str() {
        "daily" => "*-*-* 00:00",
        "weekly" => "Mon *-*-* 00:00",
        "monthly" => "*-*-01 00:00",
        text => text,
    };
    let Some((normal, dates)) = next_dates(text, since, count) else {
        return Some(Run::Error(ReadError::CommandFailed));
    };
    let mut lines = vec![format!("Normalized form: {normal}")];
    if dates.is_empty() {
        lines.push("    Next elapse: never".into());
    }
    for (index, date) in dates.iter().enumerate() {
        let name = match index {
            0 => "Next elapse".into(),
            _ => format!("Iteration #{}", index + 1),
        };
        lines.push(format!("{name}: {date}"));
    }
    Some(Run::Success {
        stdout: lines.join("\n").into_bytes(),
        stderr: Vec::new(),
    })
}

fn next_dates(text: &str, since: u64, count: usize) -> Option<(String, Vec<String>)> {
    let mut parts: Vec<_> = text.split(' ').collect();
    let weekday = parts[0];
    let weekday = WEEKDAYS.contains(&weekday).then(|| parts.remove(0));
    let date = match parts[0].contains('-') {
        true => parts.remove(0),
        false => "*-*-*",
    };
    let [time] = parts[..] else { return None };
    let numbers: Vec<u64> = time
        .split(':')
        .map(|part| part.parse().ok().filter(|n| *n < 60))
        .collect::<Option<_>>()?;
    let (hour, minute, second) = match numbers[..] {
        [hour, minute] => (hour, minute, 0),
        [hour, minute, second] => (hour, minute, second),
        _ => return None,
    };
    let day = weekday.map(|day| format!("{day} ")).unwrap_or_default();
    let normal = format!("{day}{date} {hour:02}:{minute:02}:{second:02}");
    let fits = |wanted: &str, found: &str| {
        let mut parts = wanted.split(',');
        parts.any(|part| match part.split_once("..") {
            Some((first, last)) => (first..=last).contains(&found),
            None => part == "*" || part == found,
        })
    };
    let start = since / 86_400;
    let days = (start..start + 2000).map(|day| {
        let at = day * 86_400 + (hour * 60 + minute) * 60 + second;
        (WEEKDAYS[(day % 7) as usize], at)
    });
    let dates = days.filter_map(|(name, at)| {
        let shown = rfc3339(UNIX_EPOCH + Duration::from_secs(at));
        let (found, time) = shown.trim_end_matches('Z').split_once('T')?;
        let mut parts = date.split('-').zip(found.split('-'));
        let here = parts.all(|(wanted, found)| fits(wanted, found));
        let here = here && at > since && weekday.is_none_or(|day| day == name);
        here.then(|| format!("{name} {found} {time} UTC"))
    });
    Some((normal, dates.take(count).collect()))
}

pub fn cron(runs: bool) -> String {
    let state = if runs { "active" } else { "inactive" };
    format!("Id=cron.service\nLoadState=loaded\nActiveState={state}\nUnitFileState=enabled\n")
}

/// How one command ends, whatever it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Works,
    /// Nothing changes, although the command says that it worked.
    Nothing,
    /// The timer is enabled, but does not start.
    Half,
    /// It works, but takes 20 seconds.
    Late,
}

pub struct Timers {
    pub pool: String,
    pub switches: BTreeMap<String, Switch>,
    pub properties: BTreeMap<String, String>,
    pub cron_runs: bool,
    /// Lines of `systemctl show` for timers that someone else changed.
    pub changed: BTreeMap<String, String>,
    /// How the next commands end; without an entry they work.
    pub outcomes: VecDeque<Outcome>,
    pub units: Units,
}

impl Timers {
    pub fn new(pool: &str) -> Self {
        Self {
            pool: pool.into(),
            switches: BTreeMap::new(),
            properties: BTreeMap::new(),
            cron_runs: true,
            changed: BTreeMap::new(),
            outcomes: VecDeque::new(),
            units: Units::new(),
        }
    }

    pub fn read(&self, query: &Query) -> Option<String> {
        match query {
            Query::PoolTimers(names) => {
                let timers = names.iter().map(|id| {
                    let switch = self.switches.get(id).copied().unwrap_or_default();
                    let more = self.changed.get(id).cloned();
                    timer(id, switch, &more.unwrap_or_else(|| self.units.show(id)))
                });
                let units: Vec<_> = timers.chain([cron(self.cron_runs)]).collect();
                Some(units.join("\n"))
            }
            Query::ScheduleProperties => {
                let values = self.properties.iter();
                let values: serde_json::Map<_, _> = values
                    .map(|(name, value)| (name.clone(), json!({ "value": value })))
                    .collect();
                let datasets = json!({ &self.pool: { "properties": values } });
                Some(json!({ "datasets": datasets }).to_string())
            }
            _ => None,
        }
    }

    pub fn files() -> Files {
        let cron = "24 0 8-14 * * root if [ $(date +\\%w) -eq 0 ] && [ -x /usr/lib/zfs-linux/scrub ]; then /usr/lib/zfs-linux/scrub; fi\n\
            24 0 1-7 * * root if [ $(date +\\%w) -eq 0 ] && [ -x /usr/lib/zfs-linux/trim ]; then /usr/lib/zfs-linux/trim; fi\n";
        Files::from([(CRON, Ok(cron.into()))])
    }

    pub fn run(&mut self, args: &[String]) -> bool {
        let outcome = self.outcomes.pop_front().unwrap_or(Outcome::Works);
        if outcome == Outcome::Nothing {
            return true;
        }
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        match args[..] {
            ["enable", "--now", "--", timer] => {
                let active = outcome != Outcome::Half;
                self.switches.insert(timer.into(), [true, active]);
                active
            }
            ["daemon-reload"] => {
                self.units.reload();
                true
            }
            ["disable", "--now", "--", timer] => {
                self.switches.remove(timer);
                true
            }
            ["set", "--", setting, pool] if pool == self.pool => {
                let (name, value) = setting.split_once('=').unwrap();
                self.properties.insert(name.into(), value.into());
                true
            }
            ["inherit", "--", name, pool] if pool == self.pool => {
                self.properties.remove(name);
                true
            }
            _ => panic!("{args:?}"),
        }
    }
}
