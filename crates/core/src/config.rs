//! The settings of Zino itself from the file of the host and the file of a person (ADR 0052).
//!
//! A wrong line never keeps Zino from working: it is reported, and the next file counts.

use std::fmt;

use serde::{Deserialize, Serialize};
pub mod sign_in;

use toml_edit::{Array, Document, DocumentMut, Item, Table, TableLike, Value, value};

/// The defaults of the host. Zino never writes it.
pub const HOST_FILE: &str = "/etc/zino/config.toml";
/// The choices of a person, below the home.
pub const PERSON_FILE: &str = ".config/zino/config.toml";
/// Neither file may be larger.
pub const MAX_SIZE: usize = 64 * 1024;
const MAX_FAVORITES: usize = 100;
/// Nobody reads more of them at once.
const MAX_PROBLEMS: usize = 20;

pub const THEMES: [(&str, &str); 17] = [
    ("system", "System"),
    ("light", "Light"),
    ("dark", "Dark"),
    ("nord", "Nord"),
    ("dracula", "Dracula"),
    ("gruvbox-dark", "Gruvbox Dark"),
    ("gruvbox-light", "Gruvbox Light"),
    ("rose-pine", "Rosé Pine"),
    ("rose-pine-dawn", "Rosé Pine Dawn"),
    ("github-dark", "GitHub Dark"),
    ("github-light", "GitHub Light"),
    ("catppuccin-mocha", "Catppuccin Mocha"),
    ("catppuccin-latte", "Catppuccin Latte"),
    ("solarized-dark", "Solarized Dark"),
    ("solarized-light", "Solarized Light"),
    ("tokyo-night", "Tokyo Night"),
    ("one-dark", "One Dark"),
];
/// The first one of both counts without any file.
pub const TEXT_SIZES: [(&str, &str); 4] = [
    ("normal", "Normal"),
    ("small", "Small"),
    ("large", "Large"),
    ("larger", "Larger"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Theme,
    TextSize,
    Favorites,
}

pub const KEYS: [Key; 3] = [Key::Theme, Key::TextSize, Key::Favorites];

impl Key {
    /// Its table and its name in the file.
    pub fn place(self) -> (&'static str, &'static str) {
        match self {
            Self::Theme => ("appearance", "theme"),
            Self::TextSize => ("appearance", "text_size"),
            Self::Favorites => ("host", "favorites"),
        }
    }

    fn at(table: &str, name: &str) -> Option<Self> {
        KEYS.into_iter().find(|key| key.place() == (table, name))
    }
}

/// A value that is known to be valid. Nothing else reaches a page or a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    Theme(&'static str),
    TextSize(&'static str),
    /// Names of module parameters, in their order and each once.
    Favorites(Vec<String>),
}

/// The known name for `text`.
fn one_of(known: &[(&'static str, &str)], text: &str) -> Option<&'static str> {
    known
        .iter()
        .map(|(name, _)| *name)
        .find(|name| *name == text)
}

fn valid_parameter(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    (1..=64).contains(&name.len()) && name.bytes().all(allowed)
}

impl Setting {
    pub fn key(&self) -> Key {
        match self {
            Self::Theme(_) => Key::Theme,
            Self::TextSize(_) => Key::TextSize,
            Self::Favorites(_) => Key::Favorites,
        }
    }

    /// One of the two settings with a fixed list of names.
    pub fn named(key: Key, name: &str) -> Option<Self> {
        match key {
            Key::Theme => one_of(&THEMES, name).map(Self::Theme),
            Key::TextSize => one_of(&TEXT_SIZES, name).map(Self::TextSize),
            Key::Favorites => None,
        }
    }

    pub fn favorites(names: Vec<String>) -> Option<Self> {
        let once = |(at, name): (usize, &String)| !names[..at].contains(name);
        let valid = names.len() <= MAX_FAVORITES
            && names.iter().all(|name| valid_parameter(name))
            && names.iter().enumerate().all(once);
        valid.then_some(Self::Favorites(names))
    }

    fn read(key: Key, found: &Item) -> Result<Self, String> {
        match key {
            Key::Theme | Key::TextSize => {
                let name = found.as_str().ok_or("This has to be a text in quotes.")?;
                Self::named(key, name).ok_or_else(|| format!("“{name}” does not exist."))
            }
            Key::Favorites => {
                let list = found.as_array().ok_or("This has to be a list.")?;
                let names = list.iter().map(|name| name.as_str().map(str::to_owned));
                names
                    .collect::<Option<_>>()
                    .and_then(Self::favorites)
                    .ok_or_else(|| {
                        format!("This has to be a list of up to {MAX_FAVORITES} parameter names, each once.")
                    })
            }
        }
    }

    fn value(&self) -> Value {
        match self {
            Self::Theme(name) | Self::TextSize(name) => (*name).into(),
            Self::Favorites(names) => names.iter().map(String::as_str).collect::<Array>().into(),
        }
    }
}

impl<'de> Deserialize<'de> for Setting {
    /// A message can hold no more than a file could.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case", deny_unknown_fields)]
        enum Raw {
            Theme(String),
            TextSize(String),
            Favorites(Vec<String>),
        }
        let setting = match Raw::deserialize(deserializer)? {
            Raw::Theme(name) => Self::named(Key::Theme, &name),
            Raw::TextSize(name) => Self::named(Key::TextSize, &name),
            Raw::Favorites(names) => Self::favorites(names),
        };
        setting.ok_or_else(|| serde::de::Error::custom("no such setting"))
    }
}

/// Something in a file that does not count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Problem {
    /// From 1, if it is about one line.
    pub line: Option<usize>,
    pub text: String,
}

/// What counts of one file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    settings: Vec<Setting>,
    pub problems: Vec<Problem>,
}

impl File {
    pub fn read(text: &str) -> Self {
        Self::read_tables(text, &[])
    }

    /// Somebody else reads the tables `elsewhere`.
    fn read_tables(text: &str, elsewhere: &[&str]) -> Self {
        let mut file = Self::default();
        if text.len() > MAX_SIZE {
            file.report(
                text,
                None,
                format!("The file is larger than {MAX_SIZE} bytes."),
            );
            return file;
        }
        let document = match Document::parse(text) {
            Ok(document) => document,
            Err(error) => {
                let start = error.span().map(|span| span.start);
                let reason = error.message().trim();
                file.report(text, start, format!("This is no TOML: {reason}"));
                return file;
            }
        };
        for (table, item) in document
            .iter()
            .filter(|(table, _)| !elsewhere.contains(table))
        {
            let start = |item: &Item, name: Option<usize>| name.or(item.span().map(|s| s.start));
            let keys = document.key(table).and_then(|key| key.span());
            let at = start(item, keys.map(|span| span.start));
            if !KEYS.iter().any(|key| key.place().0 == table) {
                file.report(text, at, format!("Zino does not know “{table}”."));
                continue;
            }
            let Some(entries) = item.as_table_like() else {
                file.report(text, at, format!("“{table}” has to be a table."));
                continue;
            };
            for (name, found) in entries.iter() {
                let own = entries.key(name).and_then(|key| key.span());
                let at = start(found, own.map(|span| span.start));
                match Key::at(table, name).map(|key| Setting::read(key, found)) {
                    Some(Ok(setting)) => file.settings.push(setting),
                    Some(Err(reason)) => file.report(text, at, format!("{name}: {reason}")),
                    None => file.report(text, at, format!("Zino does not know “{table}.{name}”.")),
                }
            }
        }
        file
    }

    /// One that cannot be read at all.
    pub fn unusable(reason: String) -> Self {
        let mut file = Self::default();
        file.report("", None, reason);
        file
    }

    fn report(&mut self, text: &str, at: Option<usize>, reason: String) {
        self.add(at_line(text, at, &reason));
    }

    fn add(&mut self, problem: Problem) {
        if self.problems.len() < MAX_PROBLEMS {
            self.problems.push(problem);
        }
    }

    pub fn get(&self, key: Key) -> Option<&Setting> {
        self.settings.iter().find(|setting| setting.key() == key)
    }
}

fn at_line(text: &str, at: Option<usize>, reason: &str) -> Problem {
    let before = at.and_then(|at| text.as_bytes().get(..at));
    Problem {
        line: before.map(|before| before.iter().filter(|byte| **byte == b'\n').count() + 1),
        // A name in the file can be as long as the file.
        text: reason.chars().take(200).collect(),
    }
}

/// The file of a person, as far as Zino understands it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonFile {
    pub file: File,
    /// Tells whether the file is still the same; `None` if there is none.
    pub version: Option<String>,
}

/// Where a setting comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Person,
    Host,
    BuiltIn,
}

/// What counts for one page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub theme: (&'static str, Origin),
    pub text_size: (&'static str, Origin),
    pub favorites: (Vec<String>, Origin),
}

impl Default for Settings {
    fn default() -> Self {
        Self::merge(&File::default(), &File::default())
    }
}

impl Settings {
    pub fn merge(host: &File, person: &File) -> Self {
        let find = |key| {
            let own = person.get(key).map(|setting| (setting, Origin::Person));
            own.or(host.get(key).map(|setting| (setting, Origin::Host)))
        };
        let named = |key, built_in| match find(key) {
            Some((Setting::Theme(name) | Setting::TextSize(name), origin)) => (*name, origin),
            _ => (built_in, Origin::BuiltIn),
        };
        Self {
            theme: named(Key::Theme, THEMES[0].0),
            text_size: named(Key::TextSize, TEXT_SIZES[0].0),
            favorites: match find(Key::Favorites) {
                Some((Setting::Favorites(names), origin)) => (names.clone(), origin),
                _ => (Vec::new(), Origin::BuiltIn),
            },
        }
    }
}

/// One change of the file of a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Set(Setting),
    /// Take the key out, so that the file of the host counts.
    Reset(Key),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unchangeable {
    /// The file is no TOML. A change could lose what the person wrote.
    Broken,
    /// The name of the table stands for something else.
    Taken,
    TooLarge,
}

impl fmt::Display for Unchangeable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Broken => "The file is no TOML, so Zino leaves it alone.",
            Self::Taken => "The file uses the name of this section for something else.",
            Self::TooLarge => "The file would be too large.",
        })
    }
}

impl Change {
    pub fn key(&self) -> Key {
        match self {
            Self::Set(setting) => setting.key(),
            Self::Reset(key) => *key,
        }
    }
}

/// The text of the file with this change. Everything else in it stays as it is.
pub fn change(text: &str, change: &Change) -> Result<String, Unchangeable> {
    let mut document: DocumentMut = text.parse().map_err(|_| Unchangeable::Broken)?;
    let (table, name) = change.key().place();
    match (change, document.contains_key(table)) {
        (Change::Reset(_), false) => return Ok(text.into()),
        (Change::Set(_), false) => {
            document.insert(table, Item::Table(Table::new()));
        }
        (_, true) => {}
    }
    let entries = document[table].as_table_like_mut();
    let entries: &mut dyn TableLike = entries.ok_or(Unchangeable::Taken)?;
    match change {
        Change::Reset(_) => {
            if entries.remove(name).is_none() {
                return Ok(text.into());
            }
        }
        Change::Set(setting) => match entries.get_mut(name).and_then(Item::as_value_mut) {
            // A comment behind the value stays.
            Some(old) => {
                let decor = old.decor().clone();
                *old = setting.value();
                *old.decor_mut() = decor;
            }
            None => {
                entries.insert(name, value(setting.value()));
            }
        },
    }
    let changed = document.to_string();
    match changed.len() > MAX_SIZE {
        true => Err(Unchangeable::TooLarge),
        false => Ok(changed),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const FILE: &str = "# My choices\n[appearance]\n# quiet\ntheme = \"nord\" # for the evening\n\
        text_size = 'large'\nown = 1\n\n[host]\nfavorites = [\"zfs_arc_max\"]\n\n[other]\nx = 2\n";

    fn theme(name: &str) -> Change {
        Change::Set(Setting::named(Key::Theme, name).unwrap())
    }

    fn lines(text: &str) -> Vec<Option<usize>> {
        let problems = File::read(text).problems.into_iter();
        problems.map(|problem| problem.line).collect()
    }

    #[test]
    fn each_key_counts_by_itself_and_the_person_wins() {
        let host = File::read("[appearance]\ntheme = \"dracula\"\ntext_size = \"small\"\n");
        let person =
            File::read("[appearance]\ntheme = \"nord\"\n[host]\nfavorites = [\"a\", \"b\"]");
        let both = Settings::merge(&host, &person);
        assert_eq!(both.theme, ("nord", Origin::Person));
        assert_eq!(both.text_size, ("small", Origin::Host));
        assert_eq!(
            both.favorites,
            (vec!["a".into(), "b".into()], Origin::Person)
        );
        let host_only = Settings::merge(&host, &File::default());
        assert_eq!(host_only.theme, ("dracula", Origin::Host));
        let none = Settings::default();
        assert_eq!(none.theme, ("system", Origin::BuiltIn));
        assert_eq!(none.text_size, ("normal", Origin::BuiltIn));
    }

    #[test]
    fn an_empty_list_of_a_person_replaces_that_of_the_host() {
        let host = File::read("[host]\nfavorites = [\"zfs_arc_max\"]\n");
        let person = File::read("[host]\nfavorites = []\n");
        assert_eq!(
            Settings::merge(&host, &person).favorites,
            (vec![], Origin::Person)
        );
    }

    #[test]
    fn a_wrong_line_is_named_and_the_rest_counts() {
        let text = "[appearance]\ntheme = \"pink\"\ntext_size = \"large\"\ncolor = 1\n[colors]\n";
        let file = File::read(text);
        assert_eq!(lines(text), [Some(2), Some(4), Some(5)]);
        assert_eq!(file.problems[0].text, "theme: “pink” does not exist.");
        assert_eq!(file.get(Key::Theme), None);
        assert_eq!(file.get(Key::TextSize), Some(&Setting::TextSize("large")));

        for (text, line) in [
            ("appearance = 3", 1),
            ("\n[appearance]\ntheme = 3", 3),
            ("[host]\nfavorites = \"a\"", 2),
            ("[host]\nfavorites = [\"a\", 1]", 2),
            ("[host]\nfavorites = [\"a\", \"a\"]", 2),
            ("[host]\nfavorites = [\"../a\"]", 2),
            ("[appearance]\ntheme = \"nord\"\ntheme = \"dark\"", 3),
            ("[appearance]\ntheme =", 2),
        ] {
            assert_eq!(lines(text), [Some(line)], "{text}");
            assert_eq!(
                Settings::merge(&File::default(), &File::read(text)),
                Settings::default()
            );
        }
        assert_eq!(lines(&"#".repeat(MAX_SIZE + 1)), [None]);
    }

    #[test]
    fn a_change_touches_one_value() {
        let changed = change(FILE, &theme("dracula")).unwrap();
        assert_eq!(changed, FILE.replace("\"nord\"", "\"dracula\""));
        let favorites = Setting::favorites(vec!["zfs_txg_timeout".into(), "zfs_arc_min".into()]);
        let changed = change(FILE, &Change::Set(favorites.unwrap())).unwrap();
        let list = "[\"zfs_txg_timeout\", \"zfs_arc_min\"]";
        assert_eq!(changed, FILE.replace("[\"zfs_arc_max\"]", list));

        let reset = change(FILE, &Change::Reset(Key::TextSize)).unwrap();
        assert_eq!(reset, FILE.replace("text_size = 'large'\n", ""));
        assert_eq!(
            change(&reset, &Change::Reset(Key::TextSize)).unwrap(),
            reset
        );
        assert_eq!(change("", &Change::Reset(Key::Theme)).unwrap(), "");
    }

    #[test]
    fn a_new_file_and_other_ways_to_write_a_table() {
        let new = change("", &theme("nord")).unwrap();
        assert_eq!(new, "[appearance]\ntheme = \"nord\"\n");
        for text in [
            "appearance = { text_size = \"large\" }\n",
            "appearance.text_size = \"large\"\n",
        ] {
            let changed = File::read(&change(text, &theme("nord")).unwrap());
            assert!(changed.problems.is_empty(), "{text}");
            assert_eq!(changed.get(Key::Theme), Some(&Setting::Theme("nord")));
            assert_eq!(
                changed.get(Key::TextSize),
                Some(&Setting::TextSize("large"))
            );
        }
    }

    #[test]
    fn a_file_that_cannot_be_changed_safely_stays() {
        for (text, reason) in [
            ("[appearance", Unchangeable::Broken),
            ("appearance = 3\n", Unchangeable::Taken),
        ] {
            assert_eq!(change(text, &theme("nord")), Err(reason));
        }
        let full = format!("#{}\n", "x".repeat(MAX_SIZE - 2));
        assert_eq!(change(&full, &theme("nord")), Err(Unchangeable::TooLarge));
    }

    #[test]
    fn a_file_may_have_64_kib_and_no_byte_more() {
        let settings = "[appearance]\ntheme = \"nord\"\n";
        let filled = |size: usize| format!("{settings}#{}", "x".repeat(size - settings.len() - 1));
        assert_eq!(File::read(&filled(65_536)).problems, []);
        assert_eq!(File::read(&filled(65_537)).problems.len(), 1);
        let longer = |size: usize| change(&filled(size), &theme("dracula"));
        assert_eq!(longer(65_533).unwrap().len(), 65_536);
        assert_eq!(longer(65_534), Err(Unchangeable::TooLarge));
        let unusable = File::unusable("Nobody may read it.".into());
        assert_eq!(unusable.problems[0].text, "Nobody may read it.");
    }

    #[test]
    fn a_message_holds_only_known_values() {
        let read = |json: &str| serde_json::from_str::<Change>(json);
        let sent = serde_json::to_string(&theme("nord")).unwrap();
        assert_eq!(sent, r#"{"set":{"theme":"nord"}}"#);
        assert_eq!(read(&sent).unwrap(), theme("nord"));
        assert_eq!(
            read(r#"{"reset":"text_size"}"#).unwrap(),
            Change::Reset(Key::TextSize)
        );
        for wrong in [
            r#"{"set":{"theme":"pink"}}"#,
            r#"{"set":{"path":"/etc"}}"#,
            r#"{"set":{"favorites":["a b"]}}"#,
            r#"{"set":{"favorites":["a","a"]}}"#,
            r#"{"reset":"grants"}"#,
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
        let many = (0..=MAX_FAVORITES).map(|n| format!("p{n}")).collect();
        assert_eq!(Setting::favorites(many), None);
    }

    proptest! {
        /// Whatever a person writes, nothing panics, and a change either refuses or counts.
        #[test]
        fn any_text_is_read_and_changed_safely(text in "[a-z\\[\\]={}\"'#.\n ,1é]{0,80}") {
            File::read(&text);
            if let Ok(changed) = change(&text, &theme("nord")) {
                let read = File::read(&changed);
                prop_assert_eq!(read.get(Key::Theme), Some(&Setting::Theme("nord")));
            }
        }
    }
}
