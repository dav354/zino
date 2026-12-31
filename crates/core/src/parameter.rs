//! Parameters of the kernel module `zfs` and what sets them at the next start (ADR 0051).

use std::collections::BTreeMap;
use std::path::PathBuf;

use futures_util::future::join3;
use serde::{Deserialize, Serialize};

use crate::query::{Query, Run, Runner};
use crate::zpool::ReadError;

pub mod change;

pub const DIRECTORY: &str = "/sys/module/zfs/parameters";
/// Where `modprobe` looks for configuration. A file hides those of the same name further down.
pub const CONFIGURATION: [&str; 5] = [
    "/etc/modprobe.d",
    "/run/modprobe.d",
    "/usr/local/lib/modprobe.d",
    "/usr/lib/modprobe.d",
    "/lib/modprobe.d",
];
pub const COMMAND_LINE: &str = "/proc/cmdline";
pub const ARC: &str = "/proc/spl/kstat/zfs/arcstats";
pub const MOUNTS: &str = "/proc/self/mounts";
const TYPES: [&str; 14] = [
    "bool", "invbool", "charp", "string", "byte", "hexint", "short", "ushort", "int", "uint",
    "long", "ulong", "ullong", "s64",
];

/// The numbers of a type that `modinfo` names.
fn range(kind: &str) -> Option<(i128, i128)> {
    let (min, max) = match kind {
        "byte" => (0, u8::MAX.into()),
        "short" => (i16::MIN.into(), i16::MAX.into()),
        "ushort" => (0, u16::MAX.into()),
        "int" => (i32::MIN.into(), i32::MAX.into()),
        "uint" | "hexint" => (0, u32::MAX.into()),
        "long" | "s64" => (i64::MIN.into(), i64::MAX.into()),
        "ulong" | "ullong" => (0, u64::MAX.into()),
        _ => return None,
    };
    Some((min, max))
}

/// One file in [`DIRECTORY`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    pub name: String,
    /// `None` if it cannot be read.
    pub text: Option<String>,
    /// Whether it can change while the module is loaded.
    pub changeable: bool,
}

/// The files that tell the values now and at the next start.
#[derive(Debug, Clone)]
pub struct ModuleFiles {
    pub values: Result<Vec<Value>, ReadError>,
    /// Path and text in the order in which `modprobe` reads them, without the hidden ones.
    pub configuration: Result<Vec<(String, String)>, ReadError>,
    pub command_line: Result<String, ReadError>,
    pub arc: Result<String, ReadError>,
    pub mounts: Result<String, ReadError>,
}

impl Default for ModuleFiles {
    fn default() -> Self {
        Self {
            values: Err(ReadError::Unavailable),
            configuration: Err(ReadError::Unavailable),
            command_line: Err(ReadError::Unavailable),
            arc: Err(ReadError::Unavailable),
            mounts: Err(ReadError::Unavailable),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    File(String),
    CommandLine,
}

/// A value for the next start of the module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Saved {
    pub value: String,
    /// `None` if Zino finds no place that explains what `modprobe` says.
    pub source: Option<Source>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    /// As the module shows it, such as `cycle [fastest] scalar` for a selection.
    pub running: Option<String>,
    pub changeable: bool,
    /// The least and the greatest number of its type. The kernel names the type only for some.
    pub range: Option<(i128, i128)>,
    pub meaning: Option<String>,
    pub saved: Option<Saved>,
}

/// The limits of the ARC that ZFS uses, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub min: u64,
    pub max: u64,
    /// The memory that ZFS sees.
    pub memory: Option<u64>,
}

/// Every parameter, with an error for each part that is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub parameters: Result<Vec<Parameter>, ReadError>,
    pub limits: Result<Limits, ReadError>,
    /// Why no meaning or no saved value is known.
    pub meanings: Option<ReadError>,
    pub saved: Option<ReadError>,
    /// The files and the kernel command line, for a change.
    pub configuration: Result<Vec<(String, String)>, ReadError>,
    pub command_line: Result<String, ReadError>,
    /// Whether `/` is on ZFS, so that the module starts from a boot image.
    pub boots_from_zfs: Result<bool, ReadError>,
}

impl Module {
    pub fn parameter(&self, name: &str) -> Option<&Parameter> {
        let mut all = self.parameters.iter().flatten();
        all.find(|parameter| parameter.name == name)
    }

    /// The memory that ZFS sees, if it says so.
    pub fn memory(&self) -> Option<u64> {
        self.limits.as_ref().ok()?.memory
    }
}

impl Parameter {
    /// The value in use; of a selection the marked word, the only part that can be written.
    pub fn current(&self) -> Option<&str> {
        self.running.as_deref().map(marked)
    }

    /// The other words of a selection.
    pub fn others(&self) -> Vec<&str> {
        let words = self.running.iter().flat_map(|text| text.split_whitespace());
        let (marked, others): (Vec<_>, _) = words.partition(|word| word.starts_with('['));
        if marked.is_empty() {
            Vec::new()
        } else {
            others
        }
    }

    /// The saved value if the module does not run with it.
    pub fn pending(&self) -> Option<&Saved> {
        let current = self.current()?;
        self.saved
            .as_ref()
            .filter(|saved| !same(&saved.value, current))
    }
}

/// The marked word of a selection, or the whole text.
pub fn marked(text: &str) -> &str {
    let rest = text.split_once('[').map(|(_, rest)| rest);
    let marked = rest.and_then(|rest| rest.split_once(']'));
    marked.map_or(text, |(word, _)| word)
}

impl Limits {
    fn parse(arcstats: &str) -> Option<Self> {
        let value = |key: &str| {
            let mut lines = arcstats.lines().map(|line| line.split_whitespace());
            lines.find_map(|mut words| match words.next() == Some(key) {
                true => words.nth(1)?.parse().ok(),
                false => None,
            })
        };
        Some(Self {
            min: value("c_min")?,
            max: value("c_max")?,
            memory: value("memory_all_bytes"),
        })
    }
}

/// A number as the kernel reads it: decimal, hexadecimal after `0x`, octal after `0`.
pub fn number(text: &str) -> Option<i128> {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) => (-1, digits),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let lower = digits.to_ascii_lowercase();
    let value = match (lower.strip_prefix("0x"), lower.strip_prefix('0')) {
        (Some(hex), _) => i128::from_str_radix(hex, 16),
        (None, Some(octal)) if !octal.is_empty() => i128::from_str_radix(octal, 8),
        _ => lower.parse(),
    };
    value.ok().map(|value| sign * value)
}

/// Whether the module makes the same of both.
fn same(a: &str, b: &str) -> bool {
    let switch = |text: &str| match text {
        "Y" | "y" => Some(1),
        "N" | "n" => Some(0),
        _ => number(text),
    };
    a == b || switch(a).is_some_and(|a| switch(b) == Some(a))
}

/// Names and values the way the kernel splits them: at spaces outside of double quotes, which
/// may surround the value or the whole.
fn arguments(text: &str) -> Vec<(String, String)> {
    let mut quoted = false;
    let words = text.split(|c: char| {
        quoted ^= c == '"';
        c.is_ascii_whitespace() && !quoted
    });
    let words = words.filter(|word| !word.is_empty());
    let argument = |word: &str| {
        let word = match word.strip_prefix('"') {
            Some(rest) => rest.strip_suffix('"').unwrap_or(rest),
            None => word,
        };
        let (name, value) = word.split_once('=').unwrap_or((word, ""));
        let value = match value.strip_prefix('"') {
            Some(rest) => rest.strip_suffix('"').unwrap_or(rest),
            None => value,
        };
        // The kernel makes no difference between them.
        (name.replace('-', "_"), value.to_owned())
    };
    words.map(argument).collect()
}

/// What one file of `modprobe` sets for `zfs`.
fn options(text: &str) -> Vec<(String, String)> {
    let text = text.replace("\\\n", "");
    let options = text.lines().filter_map(|line| {
        let rest = line.trim_start().strip_prefix("options")?;
        let rest = rest.strip_prefix([' ', '\t'])?.trim_start();
        rest.strip_prefix("zfs")?.strip_prefix([' ', '\t'])
    });
    options.flat_map(arguments).collect()
}

/// What `modprobe -D zfs` would load the module with. Its last line names the module itself.
fn effective(output: &str) -> Option<Vec<(String, String)>> {
    let line = output.lines().last()?.strip_prefix("insmod ")?;
    let (path, options) = line.split_once(' ').unwrap_or((line, ""));
    let file = path.rsplit('/').next()?;
    file.starts_with("zfs.ko").then(|| arguments(options))
}

/// What `modinfo` says about a parameter: its meaning and the numbers of its type.
type About<'a> = (&'a str, Option<(i128, i128)>);

fn meanings(output: &str) -> BTreeMap<&str, About<'_>> {
    let lines = output.lines().filter_map(|line| line.split_once(':'));
    let plain = lines.map(|(name, text)| {
        let end = text
            .strip_suffix(')')
            .and_then(|text| text.rsplit_once('('));
        match end {
            Some((text, kind)) if TYPES.contains(&kind) => (name, (text.trim(), range(kind))),
            _ => (name, (text.trim(), None)),
        }
    });
    plain.collect()
}

fn text(run: &Run) -> Result<&str, ReadError> {
    match run {
        Run::Success { stdout, .. } => {
            std::str::from_utf8(stdout).map_err(|_| ReadError::InvalidOutput)
        }
        Run::Error(error) => Err(*error),
    }
}

/// The files that `modprobe` reads, in its order: by name, whatever their directory. `paths` come
/// in the order of [`CONFIGURATION`]; the first one with a name hides the others.
pub fn in_order(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut files = BTreeMap::new();
    for path in paths {
        let Some(name) = path.file_name().map(ToOwned::to_owned) else {
            continue;
        };
        let bytes = name.as_encoded_bytes();
        let counts = bytes.ends_with(b".conf") || bytes.ends_with(b".alias");
        if counts && !bytes.starts_with(b".") {
            files.entry(name).or_insert(path);
        }
    }
    files.into_values().collect()
}

/// The last value for each name, with the place that sets it.
fn sources(files: &[(String, String)], line: &str) -> BTreeMap<String, (String, Source)> {
    let mut sources = BTreeMap::new();
    for (path, text) in files {
        for (name, value) in options(text) {
            sources.insert(name, (value, Source::File(path.clone())));
        }
    }
    for (name, value) in arguments(line) {
        if let Some(name) = name.strip_prefix("zfs.") {
            sources.insert(name.to_owned(), (value, Source::CommandLine));
        }
    }
    sources
}

/// `modprobe` decides which value counts; the files only explain it.
fn saved(files: &ModuleFiles, effective_run: &Run) -> Result<BTreeMap<String, Saved>, ReadError> {
    let counting = effective(text(effective_run)?).ok_or(ReadError::InvalidOutput)?;
    let counting: BTreeMap<_, _> = counting.into_iter().collect();
    let configuration = files.configuration.as_ref().map_err(|error| *error)?;
    let line = files.command_line.as_ref().map_err(|error| *error)?;
    let mut sources = sources(configuration, line);
    let saved = counting.into_iter().map(|(name, value)| {
        let source = sources.remove(&name).filter(|(found, _)| *found == value);
        let source = source.map(|(_, source)| source);
        (name, Saved { value, source })
    });
    Ok(saved.collect())
}

/// Read every parameter of the loaded module. Needs no rights.
pub async fn observe(runner: &impl Runner) -> Module {
    let (files, meaning, counting) = join3(
        runner.module_files(),
        runner.run(Query::ParameterMeanings),
        runner.run(Query::ParameterOptions),
    )
    .await;
    module(files, &meaning, &counting)
}

/// The same from what somebody else read.
pub fn module(files: ModuleFiles, meaning: &Run, counting: &Run) -> Module {
    let meaning = text(meaning).map(meanings);
    let saved = saved(&files, counting);
    let limits = files
        .arc
        .and_then(|text| Limits::parse(&text).ok_or(ReadError::InvalidOutput));
    let about = |name: &str| meaning.as_ref().ok()?.get(name).copied();
    let parameters = files.values.map(|values| {
        let parameters = values.into_iter().map(|value| Parameter {
            running: value.text.map(|text| text.trim().to_owned()),
            changeable: value.changeable,
            range: about(&value.name).and_then(|(_, range)| range),
            meaning: about(&value.name).map(|(text, _)| text.to_owned()),
            saved: saved
                .as_ref()
                .ok()
                .and_then(|all| all.get(&value.name))
                .cloned(),
            name: value.name,
        });
        let mut parameters: Vec<_> = parameters.collect();
        parameters.sort_by(|a, b| a.name.cmp(&b.name));
        parameters
    });
    Module {
        parameters,
        limits,
        meanings: meaning.err(),
        saved: saved.err(),
        configuration: files.configuration,
        command_line: files.command_line,
        boots_from_zfs: files
            .mounts
            .and_then(|mounts| change::boots_from_zfs(&mounts).ok_or(ReadError::InvalidOutput)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(found: Vec<(String, String)>) -> Vec<String> {
        found
            .into_iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect()
    }

    #[test]
    fn options_split_where_modprobe_and_the_kernel_split_them() {
        let text = "# options zfs a=1\noptions zfs a=2  b=\"x y\" \"c=x y\"\n\
                    \toptions\tzfs \\\n  d-e=3\noptions zfs_other f=1\noptions spl g=1\n\
                    optionsx zfs h=1\nalias zfs i\ninstall zfs options zfs j=1\noptions zfs\n";
        assert_eq!(pairs(options(text)), ["a=2", "b=x y", "c=x y", "d_e=3"]);
        assert_eq!(
            pairs(arguments("quiet a=\"open b=1")),
            ["quiet=", "a=open b=1"]
        );
    }

    #[test]
    fn numbers_and_switches_compare_as_the_module_reads_them() {
        for (a, b) in [
            ("0x10", "16"),
            ("010", "8"),
            ("Y", "1"),
            ("n", "0"),
            ("-1", "-0x1"),
        ] {
            assert!(same(a, b), "{a} {b}");
        }
        for (a, b) in [("10", "010"), ("fastest", "scalar"), ("0x", "0"), ("", "0")] {
            assert!(!same(a, b), "{a} {b}");
        }
    }

    #[test]
    fn a_number_keeps_its_sign_and_the_range_of_its_type() {
        assert_eq!([number("-12"), number("+12")], [Some(-12), Some(12)]);
        for (kind, least, most) in [
            ("byte", 0, 255),
            ("short", -32_768, 32_767),
            ("ushort", 0, 65_535),
            ("int", -2_147_483_648, 2_147_483_647),
            ("uint", 0, 4_294_967_295),
            ("hexint", 0, 4_294_967_295),
            ("long", i64::MIN.into(), i64::MAX.into()),
            ("s64", i64::MIN.into(), i64::MAX.into()),
            ("ulong", 0, u64::MAX.into()),
            ("ullong", 0, u64::MAX.into()),
        ] {
            assert_eq!(range(kind), Some((least, most)), "{kind}");
        }
        assert_eq!(range("charp"), None);
    }

    #[test]
    fn only_the_module_itself_answers_for_its_options() {
        let line = "insmod /lib/modules/x/zfs.ko.zst a=1 \n";
        let found = effective(&format!("insmod /lib/modules/x/spl.ko b=1 \n{line}"));
        assert_eq!(found.map(pairs), Some(vec!["a=1".to_owned()]));
        assert_eq!(effective("insmod /x/zfs.ko"), Some(vec![]));
        assert_eq!(effective("install /bin/true"), None);
        assert_eq!(effective("insmod /x/spl.ko a=1"), None);
        assert_eq!(effective(""), None);
    }

    #[test]
    fn the_command_line_comes_last_and_an_unexplained_value_names_no_place() {
        let success = |text: &str| Run::Success {
            stdout: text.into(),
            stderr: Vec::new(),
        };
        let value = |name: &str| Value {
            name: name.into(),
            text: Some("5\n".into()),
            changeable: true,
        };
        let files = ModuleFiles {
            values: Ok(vec![value("b"), value("a"), value("c"), value("d")]),
            configuration: Ok(vec![(
                "/etc/modprobe.d/zfs.conf".into(),
                "options zfs a=1 b=2 c=3".into(),
            )]),
            command_line: Ok("root=/dev/sda zfs.a=9 quiet\n".into()),
            arc: Ok("c_min 4 1\nc_max 4 2\nmemory_all_bytes 4 3\n".into()),
            mounts: Ok("/dev/sda1 / ext4 rw 0 0\n".into()),
        };
        let found = module(
            files.clone(),
            &success("a:First (uint)\nb:Second (in seconds)\n"),
            &success("insmod /x/zfs.ko a=1 b=2 c=4 a=9"),
        );
        assert_eq!(
            found.limits,
            Ok(Limits {
                min: 1,
                max: 2,
                memory: Some(3),
            })
        );
        let all = found.parameters.unwrap();
        let brief: Vec<_> = all
            .iter()
            .map(|p| (p.name.as_str(), p.meaning.as_deref(), p.saved.clone()))
            .collect();
        let saved = |value: &str, source| {
            Some(Saved {
                value: value.into(),
                source,
            })
        };
        let file = Source::File("/etc/modprobe.d/zfs.conf".into());
        assert_eq!(
            brief,
            [
                ("a", Some("First"), saved("9", Some(Source::CommandLine))),
                ("b", Some("Second (in seconds)"), saved("2", Some(file))),
                ("c", None, saved("4", None)),
                ("d", None, None),
            ]
        );
        // Without its answer nothing is claimed.
        let found = module(files, &success(""), &Run::Error(ReadError::TimedOut));
        assert_eq!(found.saved, Some(ReadError::TimedOut));
        assert!(found.parameters.unwrap().iter().all(|p| p.saved.is_none()));
    }
}
