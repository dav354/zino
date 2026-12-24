//! Exports as `exports(5)` writes them, in the saved files and in the server's own table.

use super::{Access, OWN_EXPORTS, Origin, Protocol, Share, State, ZFS_EXPORTS, words};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Client {
    host: String,
    options: Options,
}

/// The options that decide who may do what. Others do not make an export another one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Options {
    write: bool,
    sync: bool,
    root_squash: bool,
    all_squash: bool,
    descendants: bool,
    guarded: bool,
    security: Vec<String>,
}

impl Options {
    fn parse(text: &str) -> Self {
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
            .filter(|_| first == b'\\')
            .and_then(|digits| u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok());
        bytes.push(octal.unwrap_or(first));
        rest = if octal.is_some() { &tail[3..] } else { tail };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The part before a comment. A quoted `#` belongs to the path.
fn without_comment(line: &str) -> &str {
    let mut quoted = false;
    let end = line.find(|c| {
        quoted ^= c == '"';
        c == '#' && !quoted
    });
    &line[..end.unwrap_or(line.len())]
}

/// Every export of a file. `exportfs` skips a line without an absolute path, and so does this.
fn parse(text: &str) -> Vec<(String, Vec<Client>)> {
    let joined = text.replace("\\\n", " ");
    let lines = joined.lines().filter_map(|line| {
        let mut words = words(without_comment(line)).into_iter();
        let path = unescape(&words.next()?);
        let mut defaults = String::new();
        let mut clients = Vec::new();
        for word in words {
            if let Some(options) = word.strip_prefix('-') {
                defaults = options.into();
                continue;
            }
            let (host, own) = word.split_once('(').unwrap_or((&word, ""));
            clients.push(Client {
                host: if host.is_empty() { "*" } else { host }.into(),
                options: Options::parse(&format!("{defaults},{}", own.trim_end_matches(')'))),
            });
        }
        if clients.is_empty() {
            clients.push(Client {
                host: "*".into(),
                options: Options::parse(&defaults),
            });
        }
        path.starts_with('/').then_some((path, clients))
    });
    lines.collect()
}

/// The saved exports with their state, then those that only the server knows.
pub(super) fn shares(saved: &[(String, String)], active: &str) -> Vec<Share> {
    let active: Vec<_> = parse(active)
        .into_iter()
        .flat_map(|(path, clients)| clients.into_iter().map(move |c| (path.clone(), c)))
        .collect();
    let files: Vec<_> = saved
        .iter()
        .flat_map(|(file, text)| parse(text).into_iter().map(move |e| (file.as_str(), e)))
        .collect();
    let mut saved = vec![false; active.len()];
    let mut shares = Vec::new();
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
            let same = |(at, c): &(String, Client)| at == path && c.host == client.host;
            // The server lists the full name of a host.
            let renamed = |(at, c): &(String, Client)| {
                let domain = c.host.strip_prefix(client.host.as_str());
                at == path && domain.is_some_and(|rest| rest.starts_with('.'))
            };
            let position = active.iter().position(same);
            match position.or_else(|| active.iter().position(renamed)) {
                Some(i) => {
                    saved[i] = true;
                    all_active &= active[i].1.options == client.options;
                }
                None => all_active = false,
            }
        }
        shares.push(share(
            path,
            clients,
            match *file {
                _ if twice => Origin::Conflict,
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
        ));
    }
    let unsaved = active.iter().zip(saved).filter(|(_, saved)| !saved);
    let unsaved = unsaved.map(|((path, client), _)| {
        let client = std::slice::from_ref(client);
        share(path, client, Origin::External, None, State::Unsaved)
    });
    shares.extend(unsaved);
    shares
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
    }
}
