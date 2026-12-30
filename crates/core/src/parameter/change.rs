//! Reviewed changes of module parameters and Zino's own file with them (ADR 0051).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Limits, Module, Parameter, Saved, Source, options, sources};
use crate::share::plan::HEADER;
use crate::zpool::ReadError;

/// The only file in which Zino saves parameters (ADR 0005).
pub const OWN: &str = "/etc/modprobe.d/zino.conf";
pub const OWN_NAME: &str = "zino.conf";
/// Names a file that the kernel writes as root.
pub const FIXED: &str = "spa_config_path";
/// Texts and selections that ZFS was loaded with, and the words that kept it from loading although
/// it takes them while it runs. It learns these only after its start. Those of processors that no
/// guest had come from its source.
const STARTS: [(&str, Tried, &[&str]); 12] = [
    (
        "icp_aes_impl",
        Tried::Words(&["cycle", "fastest"]),
        &["aesni", "generic", "x86_64"],
    ),
    (
        "icp_gcm_impl",
        Tried::Words(&["avx", "cycle", "fastest"]),
        &["generic", "pclmulqdq"],
    ),
    (
        "zfs_fletcher_4_impl",
        Tried::Words(&["fastest", "scalar"]),
        &[
            "aarch64_neon",
            "avx2",
            "avx512bw",
            "avx512f",
            "sse2",
            "ssse3",
            "superscalar",
            "superscalar4",
        ],
    ),
    (
        "zfs_vdev_raidz_impl",
        Tried::Words(&["cycle", "fastest", "original", "scalar"]),
        &[
            "aarch64_neon",
            "aarch64_neonx2",
            "avx2",
            "avx512bw",
            "avx512f",
            "sse2",
            "ssse3",
        ],
    ),
    (
        "zfs_blake3_impl",
        Tried::Words(&["avx2", "cycle", "fastest", "generic", "sse2", "sse41"]),
        &[],
    ),
    (
        "zfs_sha256_impl",
        Tried::Words(&["avx", "avx2", "cycle", "fastest", "generic", "ssse3", "x64"]),
        &[],
    ),
    (
        "zfs_sha512_impl",
        Tried::Words(&["avx", "avx2", "cycle", "fastest", "generic", "x64"]),
        &[],
    ),
    (
        "zfs_deadman_failmode",
        Tried::Words(&["continue", "panic", "wait"]),
        &[],
    ),
    // It refuses the same texts at its start as while it runs.
    ("zfs_active_allocator", Tried::All, &[]),
    ("zio_taskq_free", Tried::All, &[]),
    ("zio_taskq_read", Tried::All, &[]),
    ("zio_taskq_write", Tried::All, &[]),
];
pub const NO_START: &str = "works now, but keeps ZFS from loading at the next start";
pub const MAX_CHANGES: usize = 64;
pub const MAX_VALUE: usize = 1024;
pub const ARC_MAX: &str = "zfs_arc_max";
pub const ARC_MIN: &str = "zfs_arc_min";
/// The running module ignores a smaller maximum.
pub const LEAST_ARC_MAX: u64 = 64 << 20;
/// And a smaller minimum.
const LEAST_ARC_MIN: u64 = 32 << 20;

/// Names and values in Zino's file.
pub type Lines = BTreeMap<String, String>;
/// A new value for each name; `None` takes Zino's line away.
pub type Changes = BTreeMap<String, Option<String>>;

enum Tried {
    All,
    Words(&'static [&'static str]),
}

/// Whether ZFS loads with a value that it takes while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Loads,
    Fails,
    /// Nobody has tried it.
    Unknown,
}

/// What a value has to look like, judged by the running one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// In plain decimal digits, with a minus only if `signed`.
    Number {
        signed: bool,
    },
    /// One of these words.
    Choice(Vec<String>),
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    Read(ReadError),
    /// Zino's file was changed by hand, or another directory has one of its name.
    Foreign,
    /// `/` is on ZFS, so the change would also need a new boot image.
    BootsFromZfs,
    /// Everything is already like this.
    Unchanged,
    /// This parameter cannot take this value, and why.
    Wanted {
        name: String,
        why: String,
    },
}

/// One parameter before and after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub name: String,
    /// `None` takes Zino's line away and leaves the running value.
    pub value: Option<String>,
    /// As the module shows it, with every word of a selection.
    pub running: String,
    /// Whether it can change while the module is loaded.
    pub changeable: bool,
    pub saved: Option<Saved>,
    /// What counts at the next start. Its source is `None` if that is unclear.
    pub next: Option<Saved>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParameterPlan {
    /// Zino's whole file.
    pub before: Lines,
    pub after: Lines,
    /// The limits of the ARC in use.
    pub limits: Limits,
    /// In the order of their names, each only once.
    pub steps: Vec<Step>,
}

/// A number the way Zino writes it, so that the kernel cannot read another one.
fn plain(text: &str) -> Option<i128> {
    let value: i128 = text.parse().ok()?;
    (value.to_string() == text).then_some(value)
}

/// Whether a value can stand in the file without adding a line or an option.
fn printable(value: &str) -> bool {
    (1..=MAX_VALUE).contains(&value.len())
        && value.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
        && !value.contains(['"', '\'', '\\', '#'])
        && value.trim_matches(' ') == value
}

impl Parameter {
    pub fn kind(&self) -> Kind {
        let others = self.others();
        let current = self.current().unwrap_or_default();
        match plain(current) {
            _ if !others.is_empty() => {
                let words = std::iter::once(current).chain(others);
                Kind::Choice(words.map(str::to_owned).collect())
            }
            Some(number) => Kind::Number {
                signed: number < 0 || self.range.is_some_and(|(least, _)| least < 0),
            },
            None => Kind::Text,
        }
    }

    /// Whether Zino may change it at all, and why not.
    pub fn editable(&self) -> Result<(), &'static str> {
        if self.name == FIXED {
            return Err("It names a file that the kernel writes as root, so Zino only shows it.");
        }
        if self.running.is_none() {
            return Err("Its running value cannot be read.");
        }
        if !self.changeable && self.kind() == Kind::Text {
            return Err(
                "It takes free text and cannot change while the module is loaded, so nothing can try a value first.",
            );
        }
        Ok(())
    }

    pub fn start(&self, value: &str) -> Start {
        start(
            &self.name,
            self.running.as_deref().unwrap_or_default(),
            value,
        )
    }

    /// The words of a selection that can be chosen, and those that keep ZFS from loading.
    pub fn words(&self) -> [Vec<String>; 2] {
        let Kind::Choice(words) = self.kind() else {
            return [Vec::new(), Vec::new()];
        };
        let (fails, others) = words
            .into_iter()
            .partition(|word| self.start(word) == Start::Fails);
        [others, fails]
    }

    /// Whether the module could take `value`, as far as its form tells.
    pub fn accepts(&self, value: &str) -> Result<(), String> {
        self.editable()?;
        if !printable(value) {
            return Err(format!(
                "A value has 1 to {MAX_VALUE} printable ASCII characters without quotes, backslashes and #, and no space at either end."
            ));
        }
        match self.kind() {
            Kind::Choice(words) if !words.iter().any(|word| word == value) => {
                Err(format!("Choose one of: {}.", words.join(", ")))
            }
            Kind::Choice(_) if self.start(value) == Start::Fails => {
                Err(format!("{value} {NO_START}."))
            }
            Kind::Number { signed } => match plain(value) {
                None => {
                    Err("Enter a whole number in decimal digits, without leading zeros.".into())
                }
                Some(number) if number < 0 && !signed => {
                    Err("This parameter takes no negative number.".into())
                }
                Some(number) if number > u64::MAX.into() || number < i64::MIN.into() => {
                    Err("This number has more than 64 bits.".into())
                }
                // One that cannot change while loaded would stop the module at the next start.
                Some(number) => match self.range {
                    Some((least, most)) if !(least..=most).contains(&number) => {
                        Err(format!("Enter a number from {least} to {most}."))
                    }
                    _ => Ok(()),
                },
            },
            _ => Ok(()),
        }
    }
}

/// Whether ZFS loads with `value` for a parameter that shows `running`.
fn start(name: &str, running: &str, value: &str) -> Start {
    // Every form shows a general warning, and the trial finds what the module refuses.
    if plain(running).is_some() {
        return Start::Loads;
    }
    match STARTS.iter().find(|(known, ..)| *known == name) {
        Some((_, _, fails)) if fails.contains(&value) => Start::Fails,
        Some((_, Tried::All, _)) => Start::Loads,
        Some((_, Tried::Words(loads), _)) if loads.contains(&value) => Start::Loads,
        _ => Start::Unknown,
    }
}

/// The whole file, or `None` if there is nothing to save.
pub fn write(lines: &Lines) -> Option<String> {
    let line = |(name, value): (&String, &String)| match value.contains(' ') {
        true => format!("options zfs {name}=\"{value}\"\n"),
        false => format!("options zfs {name}={value}\n"),
    };
    let text: String = lines.iter().map(line).collect();
    (!text.is_empty()).then(|| format!("{HEADER}{text}"))
}

/// What Zino's file holds, or `None` if that is anything that Zino does not write.
pub fn read(text: &str) -> Option<Lines> {
    let lines: Lines = options(text).into_iter().collect();
    let ours = |(name, value): (&String, &String)| {
        let known = |b: u8| b == b'_' || b.is_ascii_alphanumeric();
        !name.is_empty() && name.bytes().all(known) && name != FIXED && printable(value)
    };
    let same = write(&lines).unwrap_or_default() == text;
    (same && lines.iter().all(ours)).then_some(lines)
}

/// Whether the last file system mounted at `/` is ZFS, from `/proc/self/mounts`.
pub(super) fn boots_from_zfs(mounts: &str) -> Option<bool> {
    let mut fields = mounts.lines().rev().map(|line| line.split(' '));
    fields.find_map(|mut fields| match fields.nth(1) == Some("/") {
        true => fields.next().map(|kind| kind == "zfs"),
        false => None,
    })
}

impl Module {
    /// The lines of Zino's file.
    pub fn own(&self) -> Result<Lines, Refused> {
        let files = self.configuration.as_ref();
        let mut files = files.map_err(|error| Refused::Read(*error))?.iter();
        let name = |path: &str| path.rsplit('/').next() == Some(OWN_NAME);
        match files.find(|(path, _)| name(path)) {
            None => Ok(Lines::new()),
            // It would hide one of the same name in another directory.
            Some((path, _)) if path != OWN => Err(Refused::Foreign),
            Some((_, text)) => read(text).ok_or(Refused::Foreign),
        }
    }

    /// What would set each parameter if Zino's file held `lines`.
    fn with(&self, lines: &Lines) -> Result<BTreeMap<String, (String, Source)>, ReadError> {
        let mut files = self.configuration.clone()?;
        files.retain(|(path, _)| path != OWN);
        if let Some(text) = write(lines) {
            files.push((OWN.into(), text));
        }
        let name = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
        files.sort_by_key(|(path, _)| name(path));
        let line = self.command_line.as_ref().map_err(|error| *error)?;
        Ok(sources(&files, line))
    }

    /// Whether anything could be changed here now, apart from the grant of the helper.
    pub fn ready(&self) -> Result<(), Refused> {
        let boots = self.boots_from_zfs;
        match boots.map_err(Refused::Read)? {
            true => Err(Refused::BootsFromZfs),
            false => self.own().map(drop),
        }
    }
}

impl ParameterPlan {
    pub fn inspect(module: &Module, changes: &Changes) -> Result<Self, Refused> {
        module.ready()?;
        let read = |error: &ReadError| Refused::Read(*error);
        let parameters = module.parameters.as_ref().map_err(read)?;
        if let Some(error) = &module.saved {
            return Err(read(error));
        }
        let limits = *module.limits.as_ref().map_err(read)?;
        let before = module.own()?;
        let mut after = before.clone();
        let mut steps = Vec::new();
        for (name, value) in changes {
            let refused = |why: String| Refused::Wanted {
                name: name.clone(),
                why,
            };
            let parameter = parameters.iter().find(|p| p.name == *name);
            let parameter =
                parameter.ok_or_else(|| refused("The module has no such parameter.".into()))?;
            let allowed = match value {
                Some(value) => parameter.accepts(value),
                None => parameter.editable().map_err(str::to_owned),
            };
            allowed.map_err(refused)?;
            let step = Step {
                name: name.clone(),
                value: value.clone(),
                running: parameter.running.clone().unwrap_or_default(),
                changeable: parameter.changeable,
                saved: parameter.saved.clone(),
                next: None,
            };
            if step.runs() || before.get(name) != value.as_ref() {
                match value {
                    Some(value) => after.insert(name.clone(), value.clone()),
                    None => after.remove(name),
                };
                steps.push(step);
            }
        }
        if steps.is_empty() {
            return Err(Refused::Unchanged);
        }
        if steps.len() > MAX_CHANGES {
            return Err(Refused::Wanted {
                name: steps[MAX_CHANGES].name.clone(),
                why: format!("Change at most {MAX_CHANGES} parameters at once."),
            });
        }
        let next = module.with(&after).map_err(Refused::Read)?;
        for step in &mut steps {
            // What Zino does not understand now, it does not understand afterwards either.
            let unclear = step.saved.as_ref().is_some_and(|now| now.source.is_none());
            step.next = next.get(&step.name).map(|(value, source)| Saved {
                value: value.clone(),
                source: (!unclear).then(|| source.clone()),
            });
        }
        Ok(Self {
            before,
            after,
            limits,
            steps,
        })
    }

    /// What was asked for, or `None` if a name occurs twice.
    pub fn changes(&self) -> Option<Changes> {
        let steps = self.steps.iter();
        let changes: Changes = steps.map(|s| (s.name.clone(), s.value.clone())).collect();
        (changes.len() == self.steps.len()).then_some(changes)
    }

    fn step(&self, name: &str) -> Option<&Step> {
        self.steps.iter().find(|step| step.name == name)
    }

    /// The limits of the ARC that would be asked for, with those in use for the rest.
    fn asked(&self) -> Limits {
        let asked = |name, used| {
            let value = self.step(name).and_then(|step| step.value.as_deref());
            let value = value.and_then(|value| value.parse().ok());
            value.filter(|value| *value != 0).unwrap_or(used)
        };
        Limits {
            min: asked(ARC_MIN, self.limits.min),
            max: asked(ARC_MAX, self.limits.max),
            memory: self.limits.memory,
        }
    }

    /// The parameters to write to the running module, in this order. ZFS takes a limit of the ARC
    /// only on the right side of the other one, so the one that makes room comes first.
    pub fn running(&self) -> Vec<&Step> {
        let raises = self.asked().max >= self.limits.min;
        let rank = |step: &&Step| match step.name.as_str() {
            ARC_MAX => u8::from(!raises),
            ARC_MIN => u8::from(raises),
            _ => 2,
        };
        let mut steps: Vec<_> = self.steps.iter().filter(|step| step.runs()).collect();
        steps.sort_by_key(rank);
        steps
    }

    /// What brings back the running value of `step`. Zero alone does not lift a limit of the ARC,
    /// and one that ZFS ignored does not bring back the limit that was in use.
    pub fn former(&self, step: &Step) -> Vec<String> {
        let former = step.current().to_owned();
        let used = match step.name.as_str() {
            ARC_MAX => self.limits.max,
            ARC_MIN => self.limits.min,
            _ => return vec![former],
        };
        match former == used.to_string() {
            true => vec![former],
            false => vec![used.to_string(), former],
        }
    }

    /// The limits of the ARC in use after [`Self::running`]. With each write of either parameter
    /// ZFS looks at both, at the minimum first (`arc_tuning_update` of OpenZFS 2.3 and 2.4).
    fn settled(&self) -> Limits {
        let mut limits = self.limits;
        let number = |value: &str| value.parse().unwrap_or(0);
        let shown = |name| self.step(name).map_or(0, |step| number(step.current()));
        let (mut min, mut max) = (shown(ARC_MIN), shown(ARC_MAX));
        for step in self.running() {
            let value = number(step.value.as_deref().unwrap_or_default());
            match step.name.as_str() {
                ARC_MIN => min = value,
                ARC_MAX => max = value,
                _ => continue,
            }
            if (LEAST_ARC_MIN..=limits.max).contains(&min) {
                limits.min = min;
            }
            let fits = limits.memory.is_none_or(|memory| max < memory);
            if max >= LEAST_ARC_MAX && max > limits.min && fits {
                limits.max = max;
            }
        }
        limits
    }

    /// Whether the running module would ignore the value of `step` as a limit of the ARC. Some of
    /// these values count after a restart.
    pub fn ignored(&self, step: &Step) -> bool {
        let used = match step.name.as_str() {
            ARC_MAX => self.settled().max,
            ARC_MIN => self.settled().min,
            _ => return false,
        };
        let value = step.value.as_deref().and_then(|value| value.parse().ok());
        value.is_some_and(|value: u64| value != 0 && value != used)
    }

    /// Whether everything is as it was before.
    pub fn restored(&self, module: &Module) -> bool {
        let (Ok(parameters), None) = (&module.parameters, &module.saved) else {
            return false;
        };
        let as_before = |step: &Step| {
            let now = parameters.iter().find(|p| p.name == step.name);
            now.is_some_and(|now| {
                now.running.as_ref() == Some(&step.running) && now.saved == step.saved
            })
        };
        module.limits == Ok(self.limits)
            && module.own().as_ref() == Ok(&self.before)
            && self.steps.iter().all(as_before)
    }

    /// The parameters for which `modprobe` does not say what this plan predicts.
    pub fn unlike(&self, module: &Module) -> Vec<String> {
        // Without an answer of `modprobe` nothing is proven.
        let (Ok(parameters), None) = (&module.parameters, &module.saved) else {
            return self.steps.iter().map(|step| step.name.clone()).collect();
        };
        let unlike = |step: &&Step| {
            let now = parameters.iter().find(|p| p.name == step.name);
            let unclear = step.next.as_ref().is_some_and(|next| next.source.is_none());
            !unclear && now.is_none_or(|now| now.saved != step.next)
        };
        let unlike = self.steps.iter().filter(unlike);
        unlike.map(|step| step.name.clone()).collect()
    }
}

impl Step {
    /// The part of the running value that can be written back.
    pub fn current(&self) -> &str {
        super::marked(&self.running)
    }

    /// Whether nobody has tried to load ZFS with the new value.
    pub fn untried(&self) -> bool {
        let value = self.value.as_deref();
        value.is_some_and(|value| start(&self.name, &self.running, value) == Start::Unknown)
    }

    /// Whether the running module changes.
    fn runs(&self) -> bool {
        let new = self.value.as_deref();
        self.changeable && new.is_some_and(|value| value != self.current())
    }

    /// The source that still sets the parameter after Zino's file.
    pub fn overridden(&self) -> Option<&Source> {
        self.value.as_ref()?;
        let source = self.next.as_ref()?.source.as_ref()?;
        (*source != Source::File(OWN.into())).then_some(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameter::{CONFIGURATION, arguments};

    fn parameter(name: &str, running: &str, changeable: bool) -> Parameter {
        Parameter {
            name: name.into(),
            running: Some(running.into()),
            changeable,
            range: None,
            meaning: None,
            saved: None,
        }
    }

    fn module(own: Option<&str>) -> Module {
        let own = own.map(|text| (OWN.to_owned(), text.to_owned()));
        Module {
            parameters: Ok(vec![
                parameter("a", "5", true),
                parameter("fixed", "1", false),
                parameter("fixed_text", "x", false),
                parameter("zfs_sha256_impl", "cycle [fastest] generic", true),
                parameter("zfs_vdev_raidz_impl", "cycle [fastest] scalar sse2", true),
                parameter(FIXED, "/etc/zfs/zpool.cache", true),
                parameter("zio_taskq_read", "one two", true),
                parameter(ARC_MAX, "0", true),
                parameter(ARC_MIN, "0", true),
            ]),
            limits: Ok(Limits {
                min: 100 << 20,
                max: 1000 << 20,
                memory: Some(2000 << 20),
            }),
            meanings: None,
            saved: None,
            configuration: Ok(own.into_iter().collect()),
            command_line: Ok("quiet".into()),
            boots_from_zfs: Ok(false),
        }
    }

    fn plan(changes: &[(&str, Option<&str>)]) -> Result<ParameterPlan, Refused> {
        let changes = changes
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.map(str::to_owned)));
        ParameterPlan::inspect(&module(None), &changes.collect())
    }

    #[test]
    fn a_value_has_one_form_that_nobody_reads_differently() {
        let all = module(None).parameters.unwrap();
        let accepts = |name: &str, value: &str| {
            let found = all.iter().find(|p| p.name == name).unwrap();
            found.accepts(value).is_ok()
        };
        for value in ["0", "10", "18446744073709551615"] {
            assert!(accepts("a", value) && accepts("fixed", value), "{value}");
        }
        for value in [
            "",
            "010",
            "0x10",
            "+1",
            "-1",
            "-0",
            "1 ",
            "1k",
            "1.5",
            "18446744073709551616",
            "y",
        ] {
            assert!(!accepts("a", value), "{value}");
        }
        let selection = "zfs_sha256_impl";
        assert!(accepts(selection, "generic") && accepts(selection, "fastest"));
        assert!(!accepts(selection, "[fastest]") && !accepts(selection, "avx"));
        assert!(accepts("zfs_vdev_raidz_impl", "scalar"));
        // The running module would take it.
        assert!(!accepts("zfs_vdev_raidz_impl", "sse2"));
        assert!(accepts("zio_taskq_read", "fixed,1,6 null scale null"));
        let long = "x".repeat(MAX_VALUE + 1);
        for value in [
            "", " x", "x ", "a\"b", "a'b", "a\\b", "a#b", "a\nb", "a\tb", "\u{e4}", &long,
        ] {
            assert!(!accepts("zio_taskq_read", value), "{value:?}");
        }
        assert!(accepts("zio_taskq_read", &long[1..]));
        assert!(!accepts("fixed_text", "x") && !accepts(FIXED, "/tmp/x"));
        let signed = Parameter {
            range: Some((-10, 10)),
            ..parameter("a", "5", true)
        };
        assert!(signed.accepts("-10").is_ok() && signed.accepts("11").is_err());
        let negative = parameter("a", "-1", true);
        for value in ["-2", "-9223372036854775808"] {
            assert!(negative.accepts(value).is_ok(), "{value}");
        }
        assert!(negative.accepts("-9223372036854775809").is_err());
        let counter = Parameter {
            range: Some((0, 10)),
            ..parameter("a", "0", true)
        };
        assert_eq!(counter.kind(), Kind::Number { signed: false });
        assert_eq!(parameter("a", "0", true).kind(), counter.kind());
    }

    #[test]
    fn only_a_tried_word_is_known_to_load() {
        assert_eq!(start("zio_taskq_read", "one", "two"), Start::Loads);
        let fletcher = |word: &str| start("zfs_fletcher_4_impl", "fastest", word);
        assert_eq!(
            ["scalar", "sse2", "new"].map(fletcher),
            [Start::Loads, Start::Fails, Start::Unknown]
        );
    }

    #[test]
    fn one_plan_has_a_limited_number_of_changes() {
        let names: Vec<_> = (0..=MAX_CHANGES).map(|n| format!("p{n:02}")).collect();
        let mut module = module(None);
        module.parameters = Ok(names.iter().map(|n| parameter(n, "5", true)).collect());
        let plan = |count: usize| {
            let changes = names[..count].iter().map(|n| (n.clone(), Some("6".into())));
            ParameterPlan::inspect(&module, &changes.collect())
        };
        assert_eq!(plan(MAX_CHANGES).unwrap().steps.len(), MAX_CHANGES);
        assert!(matches!(
            plan(MAX_CHANGES + 1),
            Err(Refused::Wanted { name, .. }) if name == names[MAX_CHANGES]
        ));
    }

    #[test]
    fn only_a_file_as_zino_writes_it_is_its_own() {
        let lines = Lines::from([("a".into(), "5".into()), ("words".into(), "one two".into())]);
        let text = write(&lines).unwrap();
        assert!(text.ends_with("options zfs a=5\noptions zfs words=\"one two\"\n"));
        assert_eq!(read(&text), Some(lines));
        assert_eq!(write(&Lines::new()), None);
        assert_eq!(read(""), Some(Lines::new()));
        for other in [
            format!("{text}# mine\n"),
            format!("{text}install zfs /bin/sh\n"),
            text.replace("a=5", "a=5 b=6"),
            text.replace("a=5", "a='5'"),
            text.replace("a=5", &format!("{FIXED}=/x")),
            HEADER.to_owned(),
        ] {
            assert_eq!(read(&other), None, "{other}");
        }
        let elsewhere = Module {
            configuration: Ok(vec![("/usr/lib/modprobe.d/zino.conf".into(), text)]),
            ..module(None)
        };
        assert_eq!(elsewhere.own(), Err(Refused::Foreign));
    }

    #[test]
    fn a_plan_changes_only_what_differs() {
        let own = write(&Lines::from([
            ("a".into(), "5".into()),
            ("gone".into(), "1".into()),
        ]));
        let module = module(own.as_deref());
        let inspect = |changes: &[(&str, Option<&str>)]| {
            let changes = changes
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.map(str::to_owned)));
            ParameterPlan::inspect(&module, &changes.collect())
        };
        assert_eq!(inspect(&[("a", Some("5"))]), Err(Refused::Unchanged));
        assert_eq!(inspect(&[("fixed", None)]), Err(Refused::Unchanged));
        let plan =
            inspect(&[("a", None), ("fixed", Some("2")), ("zfs_sha256_impl", None)]).unwrap();
        // A parameter that this version of ZFS no longer has keeps its line.
        let names: Vec<_> = plan.after.keys().collect();
        assert_eq!(names, ["fixed", "gone"]);
        assert!(plan.running().is_empty());
        assert_eq!(plan.steps.len(), 2);
        assert_eq!(plan.steps[0].next, None);
        assert_eq!(
            plan.steps[1].next,
            Some(Saved {
                value: "2".into(),
                source: Some(Source::File(OWN.into())),
            })
        );
        let mut twice = plan.clone();
        twice.steps.push(twice.steps[0].clone());
        assert!(plan.changes().is_some() && twice.changes().is_none());
    }

    #[test]
    fn a_later_source_is_named_and_an_unreadable_root_refuses() {
        let changes = Changes::from([("a".into(), Some("6".into()))]);
        let with = |path: &str, line: &str| Module {
            configuration: Ok(vec![(path.into(), "options zfs a=7\n".into())]),
            command_line: Ok(line.into()),
            ..module(None)
        };
        let overridden = |module: Module| {
            let plan = ParameterPlan::inspect(&module, &changes).unwrap();
            plan.steps[0].overridden().cloned()
        };
        let later = "/usr/lib/modprobe.d/zz.conf";
        let source = Source::File(later.into());
        assert_eq!(overridden(with(later, "")), Some(source));
        assert_eq!(overridden(with("/etc/modprobe.d/zfs.conf", "")), None);
        let line = with("/etc/modprobe.d/zfs.conf", "zfs.a=9");
        assert_eq!(overridden(line), Some(Source::CommandLine));
        for (root, refused) in [
            (Ok(true), Refused::BootsFromZfs),
            (Err(ReadError::Denied), Refused::Read(ReadError::Denied)),
        ] {
            let module = Module {
                boots_from_zfs: root,
                ..module(None)
            };
            assert_eq!(ParameterPlan::inspect(&module, &changes), Err(refused));
        }
        assert_eq!(
            boots_from_zfs("rootfs / rootfs rw\nr/a / zfs rw\n"),
            Some(true)
        );
        assert_eq!(
            boots_from_zfs("r/a / zfs rw\n/dev/a / ext4 rw\n"),
            Some(false)
        );
        assert_eq!(boots_from_zfs("tank /tank zfs rw\n"), None);
    }

    #[test]
    fn the_limits_of_the_arc_make_room_for_each_other() {
        let size = |mib: u64| (mib << 20).to_string();
        let order = |max: u64, min: u64| {
            let plan = plan(&[
                ("a", Some("6")),
                (ARC_MAX, Some(&size(max))),
                (ARC_MIN, Some(&size(min))),
            ])
            .unwrap();
            let names = plan.running().into_iter().map(|step| step.name.clone());
            names.collect::<Vec<_>>()
        };
        // From 100 and 1000 to a pair above, to one below, and to one between.
        assert_eq!(order(1500, 1200), [ARC_MAX, ARC_MIN, "a"]);
        assert_eq!(order(90, 70), [ARC_MIN, ARC_MAX, "a"]);
        assert_eq!(order(500, 200), [ARC_MAX, ARC_MIN, "a"]);

        let plan = plan(&[(ARC_MAX, Some(&size(500)))]).unwrap();
        // Zero alone would keep the new limit.
        assert_eq!(plan.former(&plan.steps[0]), [size(1000), "0".into()]);
    }

    #[test]
    fn a_limit_that_zfs_ignores_is_known_before() {
        let size = |mib: u64| (mib << 20).to_string();
        let ignored = |changes: &[(&str, u64)]| {
            let sizes: Vec<_> = changes.iter().map(|(_, mib)| size(*mib)).collect();
            let changes = changes.iter().zip(&sizes);
            let changes: Vec<_> = changes
                .map(|((name, _), size)| (*name, Some(size.as_str())))
                .collect();
            let plan = plan(&changes).unwrap();
            plan.steps.iter().any(|step| plan.ignored(step))
        };
        // Equal limits work only if the maximum was written first.
        for max in [1, 63, 99, 100, 2000, 9000] {
            assert!(ignored(&[(ARC_MAX, max)]), "{max}");
        }
        assert!(ignored(&[(ARC_MAX, 90), (ARC_MIN, 90)]));
        assert!(!ignored(&[(ARC_MAX, 500), (ARC_MIN, 500)]));
        assert!(!ignored(&[(ARC_MAX, 101)]) && !ignored(&[(ARC_MAX, 1999)]));
        assert!(ignored(&[(ARC_MAX, 63), (ARC_MIN, 40)]));
        assert!(!ignored(&[(ARC_MAX, 64), (ARC_MIN, 40)]));
        assert!(ignored(&[(ARC_MIN, 31)]) && !ignored(&[(ARC_MIN, 32)]));
        assert!(!ignored(&[(ARC_MAX, 500)]) && !ignored(&[(ARC_MAX, 90), (ARC_MIN, 80)]));
        assert!(ignored(&[(ARC_MIN, 1001)]) && !ignored(&[(ARC_MIN, 1000)]));
        assert!(!ignored(&[("a", 1)]));

        // It asks for a limit that ZFS did not take, and saving it changes nothing about that.
        let mut module = module(None);
        let max = &mut module.parameters.as_mut().unwrap()[7];
        assert_eq!(max.name, ARC_MAX);
        max.running = Some(size(9000));
        let changes = Changes::from([(ARC_MAX.into(), Some(size(9000)))]);
        let plan = ParameterPlan::inspect(&module, &changes).unwrap();
        assert!(plan.running().is_empty() && plan.ignored(&plan.steps[0]));
    }

    #[test]
    fn every_directory_that_modprobe_reads_is_known() {
        assert!(OWN.starts_with(CONFIGURATION[0]) && OWN.ends_with(OWN_NAME));
        assert_eq!(arguments("a=1"), [("a".to_owned(), "1".to_owned())]);
    }
}
