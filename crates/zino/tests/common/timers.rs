//! The timers of one pool, Debian's cron job and its properties, as `systemctl` and `zfs` leave
//! them.

use std::collections::{BTreeMap, VecDeque};

use serde_json::json;

use zino_core::query::Query;
use zino_core::schedule::{CRON, Files};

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
        }
    }

    pub fn read(&self, query: &Query) -> Option<String> {
        match query {
            Query::PoolTimers(names) => {
                let timers = names.iter().map(|id| {
                    let switch = self.switches.get(id).copied().unwrap_or_default();
                    let more = self.changed.get(id).map_or("", String::as_str);
                    timer(id, switch, more)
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
                let active = outcome == Outcome::Works;
                self.switches.insert(timer.into(), [true, active]);
                active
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
