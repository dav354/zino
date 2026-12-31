//! Zino's unit files and the instances of its timers, as the host and `systemctl` leave them.

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use super::timers::Units;
use zino_core::schedule::selftest::{Host, PREFIX, TESTS, own_file};
use zino_system::own::TimerFiles;

#[derive(Default)]
pub struct SelfTests {
    pub files: BTreeMap<&'static str, String>,
    /// What systemd read last.
    pub loaded: BTreeMap<&'static str, String>,
    /// The files with a time of every timer, also those of OpenZFS.
    pub units: Units,
    /// By timer, a drop-in of the operator with its date.
    pub overrides: BTreeMap<String, (String, String)>,
    pub enabled: BTreeSet<String>,
    pub active: BTreeSet<String>,
    /// By name in `/dev/disk/by-id`, the kernel's name.
    pub names: BTreeMap<String, String>,
    /// By device node of a member, the kernel's name.
    pub nodes: BTreeMap<String, String>,
    /// Device nodes of disks whose log names a failed test.
    pub bad_logs: BTreeSet<String>,
    /// Timers of these disks do not start.
    pub broken: BTreeSet<String>,
    /// This file cannot be written.
    pub full: Option<&'static str>,
    /// `daemon-reload` fails as often.
    pub reloads_fail: usize,
    /// Services whose last run failed.
    pub failed: BTreeSet<String>,
    /// The helper dies after as many more changes: none has an effect any more.
    pub dies_after: Option<usize>,
}

impl SelfTests {
    pub fn host(&self) -> Host {
        Host {
            units: self
                .files
                .iter()
                .map(|(name, text)| (*name, Ok(text.clone())))
                .collect(),
            enabled: Ok(self.enabled.clone()),
            own: Ok(self.units.files().unwrap().all(PREFIX).unwrap()),
            names: Ok(self.names.clone()),
            nodes: self.nodes.clone(),
            smartctl: true,
        }
    }

    fn dead(&mut self) -> bool {
        match &mut self.dies_after {
            Some(0) => true,
            Some(left) => {
                *left -= 1;
                false
            }
            None => false,
        }
    }

    /// Where the helper writes the files with a time, once for each step.
    pub fn timer_files(&mut self) -> io::Result<TimerFiles> {
        match self.dead() {
            true => Err(io::ErrorKind::Other.into()),
            false => self.units.files(),
        }
    }

    pub fn replace(&mut self, name: &'static str, text: Option<&str>) -> bool {
        if self.dead() {
            return false;
        }
        if text.is_some() && self.full == Some(name) {
            return false;
        }
        match text {
            Some(text) => self.files.insert(name, text.into()),
            None => self.files.remove(name),
        };
        true
    }

    /// `systemctl show` for these timers and every loaded unit.
    pub fn units(&self, timers: &[String]) -> String {
        let loaded = self.active.iter().chain(timers);
        let loaded: BTreeSet<_> = loaded.collect();
        let shown = loaded.into_iter().map(|timer| self.show(timer));
        let failed = self.failed.iter().map(|service| {
            format!("Id={service}\nLoadState=loaded\nActiveState=failed\nResult=exit-code\n")
        });
        shown.chain(failed).collect::<Vec<_>>().join("\n")
    }

    /// `systemctl show` for one timer.
    fn show(&self, id: &str) -> String {
        let (kind, _) = id.split_once('@').unwrap();
        let test = TESTS.into_iter().find(|test| kind.ends_with(test.name()));
        let test = test.unwrap();
        let [_, unit] = test.units();
        let text = self.loaded.get(unit.name);
        let state = |on: bool, yes: &'static str, no: &'static str| if on { yes } else { no };
        let mut calendar = test.date();
        let mut drop_ins = Vec::new();
        if let Some((file, date)) = self.overrides.get(id) {
            drop_ins.push(file.clone());
            calendar = date;
        }
        if let Some(date) = self.units.date(id) {
            drop_ins.push(own_file(id));
            calendar = date;
        }
        // systemd puts a path with a `\` in quotes.
        let quoted = drop_ins.iter().map(|file| match file.contains('\\') {
            true => format!("\"{}\"", file.replace('\\', "\\\\")),
            false => file.clone(),
        });
        let quoted: Vec<_> = quoted.collect();
        let load = match text {
            Some(_) => format!(
                "LoadState=loaded\nFragmentPath={}\nDropInPaths={}\nTimersCalendar={{ OnCalendar={calendar} ; next_elapse=@9 }}\n",
                unit.path,
                quoted.join(" ")
            ),
            None => "LoadState=not-found\nFragmentPath=\n".into(),
        };
        format!(
            "Id={id}\nActiveState={}\nUnitFileState={}\nNeedDaemonReload={}\n{load}",
            state(self.active.contains(id), "active", "inactive"),
            state(self.enabled.contains(id), "enabled", "disabled"),
            state(text != self.files.get(unit.name), "yes", "no"),
        )
    }

    /// `None` if the command is not about self-tests.
    pub fn run(&mut self, args: &[String]) -> Option<bool> {
        if self.dead() {
            return Some(false);
        }
        if args == ["daemon-reload"] {
            if self.reloads_fail > 0 {
                self.reloads_fail -= 1;
                return Some(false);
            }
            self.loaded = self.files.clone();
            self.units.reload();
            return Some(true);
        }
        let units = args.iter().filter(|arg| arg.starts_with(PREFIX));
        let units: Vec<_> = units.cloned().collect();
        if units.is_empty() {
            return None;
        }
        let mut done = true;
        for unit in units {
            match args[0].as_str() {
                "enable" => {
                    let disk = TESTS.into_iter().find_map(|test| test.disk(&unit));
                    let broken = disk.is_none_or(|disk| self.broken.contains(&disk));
                    if !broken {
                        self.active.insert(unit.clone());
                    }
                    done &= !broken;
                    self.enabled.insert(unit);
                }
                "disable" => {
                    self.active.remove(&unit);
                    self.enabled.remove(&unit);
                }
                "reset-failed" => done &= self.failed.remove(&unit),
                other => panic!("{other}"),
            }
        }
        Some(done)
    }
}
