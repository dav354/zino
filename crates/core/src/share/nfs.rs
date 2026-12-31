//! Exports as `exports(5)` writes them, in the saved files and in the server's own table.

use super::{Access, OWN_EXPORTS, Origin, Protocol, Share, State, ZFS_EXPORTS, own_exports, words};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Client {
    pub(super) host: String,
    pub(super) options: Options,
}

impl Client {
    /// Effective access, without comments or unrelated text from the file.
    pub(super) fn review(&self) -> String {
        let o = &self.options;
        let mut options = vec![if o.write { "rw" } else { "ro" }];
        for (enabled, option) in [
            (!o.root_squash, "no_root_squash"),
            (o.all_squash, "all_squash"),
            (!o.sync, "async"),
            (o.descendants, "crossmnt"),
            (o.guarded, "mountpoint"),
        ] {
            if enabled {
                options.push(option);
            }
        }
        let security;
        if o.security != ["sys"] {
            security = format!("sec={}", o.security.join(":"));
            options.push(&security);
        }
        format!("{} ({})", self.host, options.join(","))
    }
}

/// The options that decide who may do what. Others do not make an export another one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Options {
    pub(super) write: bool,
    pub(super) sync: bool,
    pub(super) root_squash: bool,
    all_squash: bool,
    pub(super) descendants: bool,
    guarded: bool,
    security: Vec<String>,
}

impl Options {
    pub(super) fn parse(text: &str) -> Self {
        let mut found = Self {
            write: false,
            sync: true,
            root_squash: true,
            all_squash: false,
            descendants: false,
            guarded: false,
            security: Vec::new(),
        };
        for option in text.split(',') {
            let (name, value) = option.split_once('=').unwrap_or((option, ""));
            match name {
                "rw" => found.write = true,
                "ro" => found.write = false,
                "sync" => found.sync = true,
                "async" => found.sync = false,
                "root_squash" => found.root_squash = true,
                "no_root_squash" => found.root_squash = false,
                "all_squash" => found.all_squash = true,
                "no_all_squash" => found.all_squash = false,
                "crossmnt" => found.descendants = true,
                "mountpoint" | "mp" => found.guarded = true,
                "sec" => {
                    for flavour in value.split(':') {
                        if !found.security.iter().any(|known| known == flavour) {
                            found.security.push(flavour.into());
                        }
                    }
                }
                _ => {}
            }
        }
        if found.security.is_empty() {
            found.security.push("sys".into());
        }
        found
    }
}

/// `\040` and the like in a path.
fn unescape(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let octal = tail
            .get(..3)
            .filter(|digits| first == b'\\' && digits.iter().all(|d| (b'0'..=b'7').contains(d)))
            .and_then(|digits| u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok());
        bytes.push(octal.unwrap_or(first));
        rest = if octal.is_some() { &tail[3..] } else { tail };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The part before a comment. Within a word or quotes `#` belongs to the path.
fn without_comment(line: &str) -> &str {
    let (mut quoted, mut between) = (false, true);
    let end = line.find(|c: char| {
        quoted ^= c == '"';
        let starts = std::mem::replace(&mut between, c.is_ascii_whitespace()) && !quoted;
        c == '#' && starts
    });
    &line[..end.unwrap_or(line.len())]
}

/// Every export of a file. `exportfs` skips a line without an absolute path, and so does this.
pub(super) fn parse(text: &str) -> Vec<(String, Vec<Client>)> {
    let exports = entries(text).into_iter().map(|(path, clients)| {
        let clients = clients.into_iter().map(|(host, options)| Client {
            host,
            options: Options::parse(&options),
        });
        (path, clients.collect())
    });
    exports.collect()
}

/// The same with the options of each client as text, defaults of the line first.
pub(super) fn entries(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let lines = joined(text).into_iter();
    lines.filter_map(|(line, _)| entry_of(&line)).collect()
}

/// The lines of a file that export `path`, as they are.
pub(super) fn lines(text: &str, path: &str) -> Vec<String> {
    let lines = joined(text).into_iter();
    let here = lines.filter(|(line, _)| entry_of(line).is_some_and(|(at, _)| at == path));
    here.map(|(_, raw)| raw.trim_end().to_owned()).collect()
}

/// Each line without its comment, and as it is. A backslash continues a line, but not a comment.
fn joined(text: &str) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    let (mut line, mut raw) = (String::new(), String::new());
    for part in text.split_inclusive('\n') {
        raw += part;
        let kept = without_comment(part);
        if let Some(kept) = kept.strip_suffix("\\\n") {
            line += kept;
            line.push(' ');
            continue;
        }
        line += kept.trim_end_matches('\n');
        lines.push((std::mem::take(&mut line), std::mem::take(&mut raw)));
    }
    lines.push((line, raw));
    lines
}

fn entry_of(line: &str) -> Option<(String, Vec<(String, String)>)> {
    let mut words = words(line).into_iter();
    let path = unescape(&words.next()?);
    let mut defaults = String::new();
    let mut clients = Vec::new();
    for word in words {
        if let Some(options) = word.strip_prefix('-') {
            defaults = options.into();
            continue;
        }
        let (host, own) = word.split_once('(').unwrap_or((&word, ""));
        let host = if host.is_empty() { "*" } else { host };
        let options = format!("{defaults},{}", own.trim_end_matches(')'));
        clients.push((host.into(), options));
    }
    if clients.is_empty() {
        clients.push(("*".into(), defaults));
    }
    path.starts_with('/').then_some((path, clients))
}

/// Whether the server's `active` client is the saved one. It lists the full name of a host.
pub(super) fn same_host(active: &Client, saved: &Client) -> bool {
    let domain = active.host.strip_prefix(saved.host.as_str());
    domain.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The entry for `client` at `path`; its exact name counts first.
fn entry(active: &[(String, Client)], path: &str, client: &Client) -> Option<usize> {
    let here = |(at, c): &(String, Client)| at == path && c.host == client.host;
    let renamed = |(at, c): &(String, Client)| at == path && same_host(c, client);
    let position = active.iter().position(here);
    position.or_else(|| active.iter().position(renamed))
}

pub(super) fn flat(exports: Vec<(String, Vec<Client>)>) -> Vec<(String, Client)> {
    let each = exports.into_iter();
    each.flat_map(|(path, clients)| clients.into_iter().map(move |c| (path.clone(), c)))
        .collect()
}

/// Whether `exports` let this client in, and then whether with the same options.
pub(super) fn offered(
    exports: &[(String, Vec<Client>)],
    path: &str,
    client: &Client,
) -> Option<bool> {
    let flat = flat(exports.to_vec());
    entry(&flat, path, client).map(|i| flat[i].1.options == client.options)
}

/// The saved exports with their state, then those that only the server knows.
pub(super) fn shares(saved: &[(String, String)], active: &str) -> Vec<Share> {
    let mut shares = Vec::new();
    visit(saved, active, |path, clients, origin, file, state| {
        shares.push(share(path, clients, origin, file, state));
    });
    shares
}

/// Classify exports before the inventory reduces client options to read or write access.
pub(super) fn visit(
    saved: &[(String, String)],
    active: &str,
    mut found: impl FnMut(&str, &[Client], Origin, Option<&str>, State),
) {
    let active = flat(parse(active));
    let edited = own_exports(saved).is_none();
    let files: Vec<_> = saved
        .iter()
        .flat_map(|(file, text)| parse(text).into_iter().map(move |e| (file.as_str(), e)))
        .collect();
    let mut saved = vec![false; active.len()];
    for (file, (path, clients)) in &files {
        // Of two entries for the same client `exportfs` uses one and ignores the other.
        let twice = files.iter().any(|(other, (at, others))| {
            (*other == OWN_EXPORTS) != (*file == OWN_EXPORTS)
                && at == path
                && others
                    .iter()
                    .any(|o| clients.iter().any(|c| c.host == o.host))
        });
        let mut all_active = true;
        for client in clients {
            match entry(&active, path, client) {
                Some(i) => {
                    saved[i] = true;
                    all_active &= active[i].1.options == client.options;
                }
                None => all_active = false,
            }
        }
        found(
            path,
            clients,
            match *file {
                _ if twice => Origin::Conflict,
                OWN_EXPORTS if edited => Origin::Edited,
                OWN_EXPORTS => Origin::Managed,
                ZFS_EXPORTS => Origin::OpenZfs,
                _ => Origin::External,
            },
            Some(file),
            if all_active {
                State::Active
            } else {
                State::Inactive
            },
        );
    }
    for ((path, client), _) in active.iter().zip(saved).filter(|(_, saved)| !saved) {
        let client = std::slice::from_ref(client);
        found(path, client, Origin::External, None, State::Unsaved);
    }
}

fn share(
    path: &str,
    clients: &[Client],
    origin: Origin,
    file: Option<&str>,
    state: State,
) -> Share {
    let access = clients.iter().map(|client| Access {
        who: client.host.clone(),
        write: client.options.write,
    });
    Share {
        protocol: Protocol::Nfs,
        name: path.into(),
        path: path.into(),
        access: access.collect(),
        origin,
        file: file.map(str::to_owned),
        state,
        guarded: clients.iter().all(|client| client.options.guarded),
        dataset: None,
        whole: false,
    }
}
