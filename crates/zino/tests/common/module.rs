//! A module in two directories of its own: ordinary files in place of those of the kernel, and a
//! `modprobe` that reads the configuration like the real one.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use zino_core::parameter::change::{ARC_MAX, ARC_MIN};
use zino_core::parameter::{ModuleFiles, Value};
use zino_core::query::{Query, Run};
use zino_core::reason::Reason;
use zino_core::zpool::ReadError;
use zino_helper::Places;

pub struct Module {
    dir: PathBuf,
    /// Names with a value that the module refuses.
    pub refused: Vec<(&'static str, &'static str)>,
    /// Names whose value the module takes without using it.
    pub deaf: Vec<&'static str>,
    /// Names whose next value takes this long.
    pub late: BTreeMap<String, Duration>,
    /// Limits of the ARC in use and the memory.
    pub limits: [u64; 3],
    pub mounts: Result<String, ReadError>,
    pub command_line: String,
    /// What `modprobe` says instead of what the files hold.
    pub modprobe: Option<Run>,
    /// Whether each of its next calls fails.
    pub fails: RefCell<VecDeque<bool>>,
}

pub const OWN: &str = "zino.conf";

impl Module {
    pub fn new(parameters: &[(&str, &str, u32)]) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zino-module-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        for part in ["parameters", "modprobe.d"] {
            fs::create_dir(dir.join(part)).unwrap();
            fs::set_permissions(dir.join(part), Permissions::from_mode(0o755)).unwrap();
        }
        for (name, value, mode) in parameters {
            let path = dir.join("parameters").join(name);
            fs::write(&path, format!("{value}\n")).unwrap();
            fs::set_permissions(path, Permissions::from_mode(*mode)).unwrap();
        }
        Self {
            dir,
            refused: Vec::new(),
            deaf: Vec::new(),
            late: BTreeMap::new(),
            limits: [100 << 20, 1000 << 20, 4000 << 20],
            mounts: Ok("/dev/sda1 / ext4 rw 0 0\n".into()),
            command_line: "quiet\n".into(),
            modprobe: None,
            fails: RefCell::default(),
        }
    }

    pub fn configuration(&self, name: &str) -> PathBuf {
        self.dir.join("modprobe.d").join(name)
    }

    pub fn parameter(&self, name: &str) -> PathBuf {
        self.dir.join("parameters").join(name)
    }

    pub fn running(&self, name: &str) -> String {
        let text = fs::read_to_string(self.parameter(name)).unwrap();
        text.trim().to_owned()
    }

    pub fn own(&self) -> Option<String> {
        fs::read_to_string(self.configuration(OWN)).ok()
    }

    pub fn places(&self) -> Result<Places, Reason> {
        let owner = fs::metadata(&self.dir).unwrap().uid();
        let part = |name| self.dir.join(name);
        Places::open(&part("parameters"), &part("modprobe.d"), owner)
    }

    /// As the kernel shows them.
    pub fn values(&self) -> Vec<Value> {
        let entries = fs::read_dir(self.dir.join("parameters")).unwrap();
        let value = |entry: fs::DirEntry| Value {
            name: entry.file_name().into_string().unwrap(),
            text: fs::read_to_string(entry.path()).ok(),
            changeable: entry.metadata().unwrap().mode() & 0o200 != 0,
        };
        entries.map(|entry| value(entry.unwrap())).collect()
    }

    pub fn sorted(&self) -> Vec<(String, String)> {
        let entries = fs::read_dir(self.dir.join("modprobe.d")).unwrap();
        let names = entries.map(|e| e.unwrap().file_name().into_string().unwrap());
        let names = names.filter(|name| name.ends_with(".conf") && !name.starts_with('.'));
        let mut files: Vec<_> = names
            .filter_map(|name| {
                let text = fs::read_to_string(self.configuration(&name)).ok()?;
                Some((format!("/etc/modprobe.d/{name}"), text))
            })
            .collect();
        files.sort();
        files
    }

    pub fn files(&self) -> ModuleFiles {
        let [min, max, memory] = self.limits;
        ModuleFiles {
            // The helper reads these itself, through the directory it opened.
            values: Err(ReadError::Unavailable),
            configuration: Ok(self.sorted()),
            command_line: Ok(self.command_line.clone()),
            arc: Ok(format!(
                "c_min 4 {min}\nc_max 4 {max}\nmemory_all_bytes 4 {memory}\n"
            )),
            mounts: self.mounts.clone(),
        }
    }

    pub fn read(&self, query: &Query) -> Run {
        if *query == Query::ParameterMeanings {
            return ok(b"zfs_txg_timeout:Max seconds worth of delta per txg (uint)\n");
        }
        if self.fails.borrow_mut().pop_front() == Some(true) {
            return Run::Error(ReadError::TimedOut);
        }
        if let Some(run) = &self.modprobe {
            return run.clone();
        }
        let mut line = "insmod /lib/modules/x/zfs.ko".to_owned();
        for (_, text) in self.sorted() {
            for options in text.lines().filter_map(|l| l.strip_prefix("options zfs ")) {
                line += &format!(" {options}");
            }
        }
        for word in self.command_line.split_whitespace() {
            if let Some(option) = word.strip_prefix("zfs.") {
                line += &format!(" {option}");
            }
        }
        ok(format!("insmod /lib/modules/x/spl.ko\n{line}\n").as_bytes())
    }

    /// What the kernel does with a written value.
    pub fn set(&mut self, places: &Places, name: &str, value: &str) -> bool {
        if self.refused.contains(&(name, value)) {
            return false;
        }
        if self.deaf.contains(&name) {
            return true;
        }
        let shown = self.running(name);
        let shown = match shown.contains('[') {
            false => value.to_owned(),
            true => {
                let words = shown.split(' ').map(|word| word.trim_matches(['[', ']']));
                let mark = |word: &str| match word == value {
                    true => format!("[{word}]"),
                    false => word.to_owned(),
                };
                words.map(mark).collect::<Vec<_>>().join(" ")
            }
        };
        let taken = places.set(name, &shown).is_ok();
        if [ARC_MIN, ARC_MAX].contains(&name) {
            // As `arc_tuning_update` of OpenZFS: each write looks at both, at the minimum first.
            let asked = |name| fs::read_to_string(self.parameter(name)).ok();
            let asked = [ARC_MIN, ARC_MAX].map(asked);
            let asked = asked.map(|text| text.and_then(|text| text.trim().parse().ok()));
            let [min, max, memory] = &mut self.limits;
            if let Some(new) = asked[0].filter(|new| (32 << 20..=*max).contains(new)) {
                *min = new;
            }
            let fits = |new: &u64| (64 << 20..*memory).contains(new) && new > min;
            if let Some(new) = asked[1].filter(fits) {
                *max = new;
            }
        }
        taken
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn ok(stdout: &[u8]) -> Run {
    Run::Success {
        stdout: stdout.into(),
        stderr: Vec::new(),
    }
}
