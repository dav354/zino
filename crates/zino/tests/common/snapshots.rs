//! Zino's file for sanoid and the units that run it, as the host and `systemctl` leave them.

use std::collections::BTreeMap;

use zino_core::schedule::policy::Policies;
use zino_core::schedule::snapshots::{Host, SERVICE, TIMER, UNITS};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshots {
    pub missing: bool,
    pub config: Option<String>,
    /// When the policies were written.
    pub changed: Option<u64>,
    pub files: BTreeMap<&'static str, String>,
    /// What systemd read last.
    pub loaded: BTreeMap<&'static str, String>,
    pub enabled: bool,
    pub active: bool,
    pub failed: bool,
    /// The policies that sanoid was asked about.
    pub tried: Vec<String>,
    /// sanoid does not take any.
    pub refuses: bool,
    /// The change with this number has no effect.
    pub fails: Option<usize>,
    /// Nor has any after it: the helper is gone.
    pub dies: bool,
    pub changes: usize,
}

impl Snapshots {
    pub fn host(&self) -> Host {
        let units = self.files.iter();
        Host {
            sanoid: !self.missing,
            config: Ok(self.config.clone()),
            changed: self.changed,
            units: units
                .map(|(name, text)| (*name, Ok(text.clone())))
                .collect(),
        }
    }

    pub fn policies(&self) -> Policies {
        let config = self.config.as_deref();
        config.map_or_else(Policies::default, |text| Policies::read(text).unwrap())
    }

    pub fn accept(&mut self, text: String) -> bool {
        self.tried.push(text);
        !self.refuses
    }

    fn change(&mut self) -> bool {
        self.changes += 1;
        self.fails.is_none_or(|fails| match self.dies {
            true => self.changes < fails,
            false => self.changes != fails,
        })
    }

    pub fn replace(&mut self, text: Option<String>) -> bool {
        let works = self.change();
        if works {
            self.config = text;
        }
        works
    }

    pub fn replace_unit(&mut self, name: &'static str, text: Option<&str>) -> bool {
        let works = self.change();
        if works {
            match text {
                Some(text) => self.files.insert(name, text.into()),
                None => self.files.remove(name),
            };
        }
        works
    }

    pub fn run(&mut self, args: &[String]) -> bool {
        if !self.change() {
            return false;
        }
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        match args[..] {
            ["daemon-reload"] => self.loaded = self.files.clone(),
            ["enable", "--now", "--", TIMER] => {
                if !self.loaded.contains_key(TIMER) {
                    return false;
                }
                (self.enabled, self.active) = (true, true);
            }
            ["disable", "--now", "--", TIMER] => (self.enabled, self.active) = (false, false),
            ["reset-failed", "--", SERVICE] => self.failed = false,
            _ => panic!("{args:?}"),
        }
        true
    }

    /// `systemctl show` for both units.
    pub fn units(&self) -> String {
        let state = |on: bool, yes: &'static str, no: &'static str| if on { yes } else { no };
        let blocks = UNITS.iter().map(|unit| {
            let loaded = self.loaded.get(unit.name);
            let active = match unit.name == TIMER {
                true => state(self.active, "active", "inactive"),
                false => state(self.failed, "failed", "inactive"),
            };
            format!(
                "Id={}\nLoadState={}\nActiveState={active}\nUnitFileState={}\nFragmentPath={}\nNeedDaemonReload={}\n",
                unit.name,
                state(loaded.is_some(), "loaded", "not-found"),
                state(self.enabled && unit.name == TIMER, "enabled", ""),
                loaded.map_or("", |_| unit.path),
                state(loaded != self.files.get(unit.name), "yes", "no"),
            )
        });
        blocks.collect::<Vec<_>>().join("\n")
    }
}
