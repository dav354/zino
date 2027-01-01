//! Names replaced by placeholders, so that an operator can show a report to others.
//!
//! A known name is replaced wherever it stands. In free text, everything that looks like a path, a
//! dataset, an address or a long number is replaced too, because it may name what is gone.

use std::collections::BTreeMap;
use std::net::IpAddr;

use crate::format::misleading;

/// They say nothing about a host, and a report without them would be hard to read.
const PLAIN: [&str; 5] = ["nobody", "root", "zfs", "zino", "zpool"];

/// Files that every host with Zino can have, and places that hold only programs.
const FILES: [&str; 11] = [
    "/dev/zfs",
    "/etc/default/zino",
    "/etc/exports",
    "/etc/exports.d/zino.exports",
    "/etc/modprobe.d/zino.conf",
    "/etc/nfs.conf",
    "/etc/nfs.conf.d/zino.conf",
    "/etc/samba/smb.conf",
    "/etc/samba/zino.conf",
    "/var/lib/zino/history.json",
    "/var/lib/zino/seen.json",
];
const PROGRAMS: [&str; 3] = ["/usr/bin/", "/usr/sbin/", "/run/zino/"];

/// Longer numbers name a pool or a disk. The time in seconds has ten digits.
const LONG: usize = 11;

/// Around what is already replaced while the rest of a line is read. Nothing assigns them.
const DONE: [char; 2] = ['\u{e000}', '\u{e001}'];

/// What a name belongs to, which its placeholder says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Pool,
    Data,
    Snapshot,
    Share,
    Person,
    Group,
    Host,
    Disk,
    Path,
    Id,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Self::Pool => "pool",
            Self::Data => "data",
            Self::Snapshot => "snap",
            Self::Share => "share",
            Self::Person => "person",
            Self::Group => "group",
            Self::Host => "host",
            Self::Disk => "disk",
            Self::Path => "path",
            Self::Id => "id",
        }
    }
}

/// Gives each name one placeholder for a whole report.
#[derive(Debug, Default)]
pub struct Redactor {
    /// Show every name as it is.
    keep: bool,
    known: BTreeMap<String, String>,
    counts: BTreeMap<Kind, u32>,
}

impl Redactor {
    pub fn new(keep: bool) -> Self {
        Self {
            keep,
            ..Self::default()
        }
    }

    /// The placeholder of one name, always the same.
    pub fn name(&mut self, kind: Kind, name: &str) -> String {
        if self.keep || name.is_empty() || PLAIN.contains(&name) || done(name) {
            return clean(name);
        }
        if let Some(known) = self.known.get(name) {
            return known.clone();
        }
        let count = self.counts.entry(kind).or_default();
        let placeholder = loop {
            *count += 1;
            let new = format!("{}{count}", kind.word());
            // Somebody may really call a pool `pool2`.
            if new != name && !self.known.contains_key(&new) {
                break new;
            }
        };
        self.known.insert(name.into(), placeholder.clone());
        placeholder
    }

    /// A dataset, or snapshots of one such as `tank/media@a,b`, part by part.
    pub fn dataset(&mut self, name: &str) -> String {
        let (dataset, snapshots) = match name.split_once('@') {
            Some((dataset, snapshots)) => (dataset, Some(snapshots)),
            None => (name, None),
        };
        let parts = dataset.split('/').enumerate();
        let parts = parts.map(|(depth, part)| match depth {
            0 => self.name(Kind::Pool, part),
            _ => self.name(Kind::Data, part),
        });
        let mut shown = parts.collect::<Vec<_>>().join("/");
        if let Some(snapshots) = snapshots {
            let names = snapshots.split(',');
            let names: Vec<_> = names.map(|name| self.name(Kind::Snapshot, name)).collect();
            shown.push('@');
            shown.push_str(&names.join(","));
        }
        shown
    }

    /// Free text, such as a line of a log.
    pub fn text(&mut self, line: &str) -> String {
        if self.keep {
            return clean(line);
        }
        // A name with a space would fall apart below.
        let spaced = |(name, _): &(&String, &String)| name.contains(char::is_whitespace);
        let mut spaced: Vec<_> = self.known.iter().filter(spaced).collect();
        spaced.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
        let spaced: Vec<_> = spaced
            .into_iter()
            .map(|(name, placeholder)| (name.clone(), placeholder.clone()))
            .collect();
        let mut line = line.replace(DONE, "?");
        for (name, placeholder) in spaced {
            let placeholder = format!("{}{placeholder}{}", DONE[0], DONE[1]);
            line = replace(&line, &name, &placeholder);
        }
        let mut shown = String::new();
        let mut token = String::new();
        for c in line.chars() {
            if c.is_whitespace() || "'\"`()[]<>{};|".contains(c) || misleading(c) {
                shown.push_str(&self.token(&token));
                token.clear();
                shown.push_str(&clean(c.encode_utf8(&mut [0; 4])));
            } else {
                token.push(c);
            }
        }
        shown.push_str(&self.token(&token));
        shown.replace(DONE, "")
    }

    /// One word of free text.
    fn token(&mut self, token: &str) -> String {
        if token.is_empty() || done(token) {
            return token.into();
        }
        if self.known.contains_key(token) && !token.starts_with('/') {
            return self.name(Kind::Id, token);
        }
        let word = token.trim_end_matches(['.', ',', ':', '!', '?']);
        if word != token {
            return self.token(word) + &token[word.len()..];
        }
        if let Some(word) = token.strip_prefix([',', ':', '=']) {
            return token[..1].to_owned() + &self.token(word);
        }
        if let Some((key, value)) = token.split_once('=')
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return format!("{}={}", self.inside(key), self.value(key, value));
        }
        if let Some((unit, rest)) = token.split_once('@')
            && let Some((instance, suffix)) = rest.rsplit_once('.')
            && matches!(suffix, "service" | "timer" | "socket")
        {
            let kind = match unit.starts_with("zino-selftest") {
                true => Kind::Disk,
                false => Kind::Pool,
            };
            return format!("{unit}@{}.{suffix}", self.name(kind, &unescape(instance)));
        }
        if let Some((scheme, rest)) = token.split_once("://") {
            return format!("{scheme}://{}", self.address(rest));
        }
        if let Some(shown) = self.ip(token) {
            return shown;
        }
        if token.starts_with('/') {
            return self.path(token);
        }
        // `3/4` is a count.
        let counts = token
            .bytes()
            .all(|b| b.is_ascii_digit() || b"/.,:%-+".contains(&b));
        if !counts && token.contains(['/', '@']) {
            return self.dataset(&unescape(token));
        }
        let hex = |b: u8| b.is_ascii_hexdigit() || b"-:".contains(&b);
        let digits = token.bytes().filter(u8::is_ascii_digit).count();
        let number = token.bytes().all(|b| b.is_ascii_digit()) && digits >= LONG;
        // A date with its time also has only such characters, but a `T`.
        if number || token.len() > LONG && digits > 0 && token.bytes().all(hex) && !dated(token) {
            return self.name(Kind::Id, token);
        }
        self.inside(token)
    }

    /// What Zino writes behind a key in its log.
    fn value(&mut self, key: &str, value: &str) -> String {
        let plain = unescape(value);
        match key {
            _ if matches!(value, "" | "?") => value.into(),
            "pool" | "dataset" | "target" | "snapshot" => self.dataset(&plain),
            "person" | "user" | "account" => self.name(Kind::Person, &plain),
            "group" => self.name(Kind::Group, &plain),
            "share" => self.name(Kind::Share, &plain),
            "disk" => self.name(Kind::Disk, &plain),
            // Times such as `*:0/15`.
            "wanted" | "short" | "long" => self.inside(value),
            _ => self.token(value),
        }
    }

    fn path(&mut self, path: &str) -> String {
        let program = PROGRAMS.iter().any(|start| {
            let name = path.strip_prefix(start);
            name.is_some_and(|name| !name.is_empty() && !name.contains('/'))
        });
        match program || path == "/" || FILES.contains(&path) {
            true => path.into(),
            false => format!("/{}", self.name(Kind::Path, path)),
        }
    }

    /// The rest of a URL, which nothing but this host itself may keep.
    fn address(&mut self, rest: &str) -> String {
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        match self.ip(host) {
            Some(shown) if shown == host && host == rest => shown,
            _ => self.name(Kind::Host, host),
        }
    }

    /// An address, with a port or the size of its network. Those of this host itself say nothing.
    fn ip(&mut self, token: &str) -> Option<String> {
        let whole = token.trim_matches(['[', ']']);
        let (start, end) = match whole.split_once(['/', '%']) {
            Some((start, _)) => (start, &whole[start.len()..]),
            None => match whole.rsplit_once(':') {
                Some((start, port)) if start.contains('.') => {
                    (start, &whole[whole.len() - port.len() - 1..])
                }
                _ => (whole, ""),
            },
        };
        let address: IpAddr = start.parse().ok()?;
        match address.is_loopback() || address.is_unspecified() {
            true => Some(token.into()),
            false => Some(self.name(Kind::Host, start) + end),
        }
    }

    /// Known names inside a word, such as `tank:` or `sda,sdb`.
    fn inside(&self, token: &str) -> String {
        let mut names: Vec<_> = self
            .known
            .iter()
            .filter(|(name, _)| token.contains(name.as_str()))
            .collect();
        names.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
        // Do not look into what was just written.
        let mut parts = vec![(token.to_owned(), false)];
        for (name, placeholder) in names {
            let split = |(part, done): (String, bool)| match done {
                true => vec![(part, true)],
                false => pieces(&part, name, placeholder),
            };
            parts = parts.into_iter().flat_map(split).collect();
        }
        parts.into_iter().map(|(part, _)| clean(&part)).collect()
    }
}

fn done(name: &str) -> bool {
    let inner = name.strip_prefix(DONE[0]);
    let inner = inner.and_then(|name| name.strip_suffix(DONE[1]));
    inner.is_some_and(|name| !name.contains(DONE))
}

fn dated(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() >= 10 && bytes[4] == b'-' && bytes[7] == b'-' && token[..4].parse::<u32>().is_ok()
}

fn replace(text: &str, name: &str, placeholder: &str) -> String {
    let parts = pieces(text, name, placeholder).into_iter();
    parts.map(|(part, _)| part).collect()
}

/// `text` cut around each whole `name`, which becomes a finished `placeholder`.
fn pieces(text: &str, name: &str, placeholder: &str) -> Vec<(String, bool)> {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut parts = Vec::new();
    let mut start = 0;
    for (at, _) in text.match_indices(name) {
        let end = at + name.len();
        let joined = word(text[..at].chars().next_back()) && word(name.chars().next())
            || word(text[end..].chars().next()) && word(name.chars().next_back());
        if joined || at < start {
            continue;
        }
        parts.push((text[start..at].to_owned(), false));
        parts.push((placeholder.to_owned(), true));
        start = end;
    }
    parts.push((text[start..].to_owned(), false));
    parts
}

/// The log writes a space as `\x20` and other characters as `\u{e9}`, systemd a dash as `\x2d`.
fn unescape(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\\') {
        plain.push_str(before);
        let code = match (after.strip_prefix('x'), after.strip_prefix("u{")) {
            (Some(hex), _) if hex.is_char_boundary(2) && hex.len() >= 2 => {
                Some((&hex[..2], &hex[2..]))
            }
            (_, Some(hex)) => hex.split_once('}'),
            _ => None,
        };
        let found = code.and_then(|(hex, then)| {
            Some((char::from_u32(u32::from_str_radix(hex, 16).ok()?)?, then))
        });
        match found {
            Some((c, then)) => {
                plain.push(c);
                rest = then;
            }
            None => {
                plain.push('\\');
                rest = after;
            }
        }
    }
    plain + rest
}

/// Text of the host can carry escape sequences; show them instead of executing them.
fn clean(text: &str) -> String {
    let shown = text.chars().map(|c| match misleading(c) {
        true => format!("\\u{{{:x}}}", c as u32),
        false => c.to_string(),
    });
    shown.collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// `tank` with `media` and `my data`, `anna`, and the host `nas`.
    fn host() -> Redactor {
        let mut names = Redactor::new(false);
        assert_eq!(names.dataset("tank/media"), "pool1/data1");
        assert_eq!(names.dataset("tank/my data"), "pool1/data2");
        assert_eq!(names.name(Kind::Person, "anna"), "person1");
        assert_eq!(names.name(Kind::Host, "nas"), "host1");
        names
    }

    #[test]
    fn nothing_of_a_person_from_a_provider_is_left() {
        let mut names = Redactor::new(false);
        let line = "login: \"https://id.example/realms/home#ada\" signed in as Viewer";
        assert_eq!(
            names.text(line),
            "login: \"https://host1\" signed in as Viewer"
        );
    }

    #[test]
    fn lines_of_the_log_keep_their_sense_without_names() {
        for (line, shown) in [
            (
                "2026-12-30T20:15:00Z person=anna op=dataset.set dataset=tank/media property=atime result=done",
                "2026-12-30T20:15:00Z person=person1 op=dataset.set dataset=pool1/data1 property=atime result=done",
            ),
            // Escaped by the log, plain in a message, and gone by now.
            (
                "op=dataset.destroy target=tank/my\\x20data result=done",
                "op=dataset.destroy target=pool1/data2 result=done",
            ),
            (
                "Mount it with `zfs mount 'tank/my data'` as root.",
                "Mount it with `zfs mount 'pool1/data2'` as root.",
            ),
            (
                "job dataset=tank/old result=stale person=ben",
                "job dataset=pool1/data3 result=stale person=person2",
            ),
            (
                "target=tank/media@a,b result=done",
                "target=pool1/data1@snap1,snap2 result=done",
            ),
            (
                "cannot open tank/media/x: gone",
                "cannot open pool1/data1/data3: gone",
            ),
            // Zino's own words stay.
            (
                "zino: --datasets tank/media cannot be read. Everything else is served.",
                "zino: --datasets pool1/data1 cannot be read. Everything else is served.",
            ),
            (
                "op=schedules.timer pool=tank wanted=at:Sat\\x20*-*-*\\x2005:00/15 result=done",
                "op=schedules.timer pool=pool1 wanted=at:Sat\\x20*-*-*\\x2005:00/15 result=done",
            ),
            (
                "Started zfs-scrub@tank.service.",
                "Started zfs-scrub@pool1.service.",
            ),
            (
                "zino: cannot save the metric history in /var/lib/zino/history.json: No space",
                "zino: cannot save the metric history in /var/lib/zino/history.json: No space",
            ),
            ("refused peer uid=1000", "refused peer uid=1000"),
            (
                "Listen     http://127.0.0.1:8080",
                "Listen     http://127.0.0.1:8080",
            ),
            ("read 3/4 blocks, 50%", "read 3/4 blocks, 50%"),
            // Paths, addresses and numbers of any kind.
            (
                "in /srv/anna/taxes and /srv/anna/taxes",
                "in /path1 and /path1",
            ),
            (
                "from 192.168.1.20:445, fe80::1 and https://nas.example.org/login",
                "from host2:445, host3 and https://host4",
            ),
            (
                "dataset GUID 14328945238945234 · pool GUID 9",
                "dataset GUID id1 · pool GUID 9",
            ),
            (
                "disk wwn-0x5000c500a1b2c3d4 nvme-eui.0025385b21404321",
                "disk wwn-0x5000c500a1b2c3d4 nvme-eui.0025385b21404321",
            ),
            // Only whole names.
            (
                "the banana of anna's nas-1",
                "the banana of person1's host1-1",
            ),
            ("a \u{1b}[31mtrap", "a \\u{1b}[31mtrap"),
        ] {
            assert_eq!(host().text(line), shown);
        }
    }

    #[test]
    fn a_name_has_one_placeholder_that_no_other_name_can_be() {
        let mut names = Redactor::new(false);
        assert_eq!(names.name(Kind::Pool, "pool2"), "pool1");
        assert_eq!(names.name(Kind::Pool, "a"), "pool3");
        // The same word for another thing.
        assert_eq!(names.name(Kind::Person, "a"), "pool3");
        assert_eq!(names.text("a pool2 b"), "pool3 pool1 b");
        assert_eq!(names.name(Kind::Person, "root"), "root");
    }

    #[test]
    fn names_stay_on_request_but_not_escape_sequences() {
        let mut names = Redactor::new(true);
        assert_eq!(names.dataset("tank/media@a"), "tank/media@a");
        assert_eq!(names.text("/srv/anna \u{1b}[0m"), "/srv/anna \\u{1b}[0m");
    }

    #[test]
    fn escapes_become_characters_and_odd_ones_stay() {
        for (escaped, plain) in [
            ("a\\x20b", "a b"),
            ("\\u{e9}t\\u{e9}", "été"),
            ("\\x2", "\\x2"),
            ("\\xzz\\", "\\xzz\\"),
            ("\\u{110000}é\\", "\\u{110000}é\\"),
            ("\\xé1", "\\xé1"),
        ] {
            assert_eq!(unescape(escaped), plain);
        }
    }

    /// Every name has `qz`, which nothing else does.
    fn name() -> impl Strategy<Value = String> {
        "[a-z]{0,2}qz[a-z0-9]{0,3}([ _.:-][a-z0-9]{1,3}){0,2}"
    }

    proptest! {
        #[test]
        fn no_known_name_survives(
            names in prop::collection::vec(name(), 1..6),
            around in prop::collection::vec("[ ,:;'\"()=]|: | zfs mount | dataset=|/|@|, ", 0..8),
            picks in prop::collection::vec(any::<prop::sample::Index>(), 8),
        ) {
            let mut redactor = Redactor::new(false);
            for (i, name) in names.iter().enumerate() {
                let kind = [Kind::Pool, Kind::Data, Kind::Person, Kind::Share][i % 4];
                redactor.name(kind, name);
            }
            let words = around.iter().zip(&picks);
            let line: String = words.map(|(around, pick)| format!("{around}{}", pick.get(&names))).collect();
            // Only whole names count, so a word needs a border.
            let shown = redactor.text(&line);
            prop_assert!(!shown.contains("qz"), "{line:?} became {shown:?}");
        }

        #[test]
        fn unknown_paths_and_datasets_do_not_survive(path in "/?[a-z]{1,3}qz(/[a-z]{0,2}qz[a-z.-]{0,3}){1,3}(@[a-z]{0,2}qz)?") {
            let shown = Redactor::new(false).text(&format!("cannot use {path}, sorry"));
            prop_assert!(!shown.contains("qz"), "{path:?} became {shown:?}");
        }

        #[test]
        fn any_text_is_one_safe_line(text in any::<String>(), name in any::<String>()) {
            let mut redactor = Redactor::new(false);
            redactor.dataset(&name);
            let shown = redactor.text(&text);
            prop_assert!(!shown.chars().any(char::is_control), "{shown:?}");
        }
    }
}
