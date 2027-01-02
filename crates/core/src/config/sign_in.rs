//! Who may sign in and how, from the file of the host (ADR 0009, ADR 0052).
//!
//! Unlike the other settings, a mistake here never falls back to something more open.

use toml_edit::{Document, Item, TableLike, Value};

use super::{File, MAX_SIZE, Problem, at_line};

const TABLE: &str = "sign_in";
const PROVIDERS: &str = "oidc";
const ACCOUNTS: &str = "linux_accounts";
const CREDENTIAL: &str = "credential:";
/// The tables of this module, which count only in the file of the host.
pub(super) const TABLES: [&str; 2] = [TABLE, PROVIDERS];

/// A provider of identities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// Part of the addresses that Zino offers to it.
    pub name: String,
    /// What the button says.
    pub label: String,
    /// Exactly as the provider spells it.
    pub issuer: String,
    pub client_id: String,
    /// The name of the systemd credential with the client secret.
    pub credential: String,
    pub scopes: Vec<String>,
    pub groups_claim: String,
    pub administrators: Vec<String>,
    pub viewers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignIn {
    pub linux_accounts: bool,
    pub providers: Vec<Provider>,
    pub problems: Vec<Problem>,
}

impl SignIn {
    /// Nobody can sign in, because it is unknown what the operator wanted.
    pub fn closed() -> Self {
        Self {
            linux_accounts: false,
            providers: Vec::new(),
            problems: Vec::new(),
        }
    }

    pub fn read(text: &str) -> Self {
        let mut found = Self {
            linux_accounts: true,
            ..Self::closed()
        };
        let document = match Document::parse(text) {
            Ok(document) if text.len() <= MAX_SIZE => document,
            // The rest of Zino works on. A file that names none of this cannot have restricted it.
            _ if text.len() <= MAX_SIZE
                && ![TABLE, ACCOUNTS, PROVIDERS]
                    .iter()
                    .any(|w| text.contains(w)) =>
            {
                return found;
            }
            _ => {
                let mut closed = Self::closed();
                let reason = "It is no TOML or too large, so it is unknown who may sign in.";
                closed.report(text, None, format!("{reason} Nobody can."));
                return closed;
            }
        };
        if let Some(item) = document.get(TABLE) {
            found.read_table(text, item);
        }
        found.read_misplaced(text, document.as_table(), None);
        if let Some(item) = document.get(PROVIDERS) {
            match item.as_table_like() {
                Some(providers) => {
                    for (name, item) in providers.iter() {
                        let key = providers.key(name).and_then(|key| key.span());
                        let at = key.or(item.span()).map(|span| span.start);
                        match provider(name, item) {
                            Ok(provider) => found.providers.push(provider),
                            Err((key, reason)) => {
                                let at = key.map(|span| span.start).or(at);
                                found.report(text, at, format!("{PROVIDERS}.{name}: {reason}"));
                            }
                        }
                    }
                }
                None => found.report(
                    text,
                    item.span().map(|span| span.start),
                    format!("“{PROVIDERS}” has to be a table for each provider."),
                ),
            }
        }
        found
    }

    fn read_table(&mut self, text: &str, item: &Item) {
        let start = |item: &Item| item.span().map(|span| span.start);
        let Some(entries) = item.as_table_like() else {
            self.linux_accounts = false;
            return self.report(text, start(item), format!("“{TABLE}” has to be a table."));
        };
        for (name, value) in entries.iter() {
            let key = entries.key(name).and_then(|key| key.span());
            let at = key.map(|span| span.start).or(start(value));
            match (name, value.as_bool()) {
                // Another line may have closed them already.
                (ACCOUNTS, Some(allowed)) => self.linux_accounts &= allowed,
                (ACCOUNTS, None) => {
                    self.linux_accounts = false;
                    let reason = "This has to be true or false. Until then it counts as false.";
                    self.report(text, at, format!("{ACCOUNTS}: {reason}"));
                }
                // It may be a misspelled restriction.
                _ => {
                    self.linux_accounts = false;
                    let reason = "Until this is corrected, Linux accounts cannot sign in.";
                    self.report(
                        text,
                        at,
                        format!("Zino does not know “{TABLE}.{name}”. {reason}"),
                    );
                }
            }
        }
    }

    /// Look for what belongs into the two tables in every other place, `below` a table of the file.
    fn read_misplaced(&mut self, text: &str, entries: &dyn TableLike, below: Option<&str>) {
        let at = |name: &str| {
            let key = entries.key(name).and_then(|key| key.span());
            key.map(|span| span.start)
        };
        let provider = ["issuer", "client_id"];
        if below != Some(PROVIDERS)
            && let Some(name) = provider.iter().find(|name| entries.contains_key(name))
        {
            let reason = "A provider stands in a table [oidc.NAME]. Here it does not count.";
            self.report(text, at(name), format!("{name}: {reason}"));
        }
        for (name, item) in entries.iter() {
            // `read_table` takes care of all of it.
            if below.is_none() && name == TABLE {
                continue;
            }
            if name == ACCOUNTS || below.is_none() && resembles(name) {
                self.linux_accounts = false;
                let reason = "This belongs into the table [sign_in]. Until then, Linux accounts \
                              cannot sign in.";
                self.report(text, at(name), format!("{name}: {reason}"));
            }
            for table in tables(item) {
                self.read_misplaced(text, table, below.or(Some(name)));
            }
        }
    }

    fn report(&mut self, text: &str, at: Option<usize>, reason: String) {
        // The one list of problems and its limits are those of the whole file.
        self.problems.push(at_line(text, at, &reason));
    }
}

/// Such as `sign-in` or `SignIn`.
fn resembles(name: &str) -> bool {
    let letters = name.chars().filter(char::is_ascii_alphanumeric);
    letters
        .map(|letter| letter.to_ascii_lowercase())
        .eq("signin".chars())
}

fn tables(item: &Item) -> Vec<&dyn TableLike> {
    fn inline(value: &Value) -> Vec<&dyn TableLike> {
        match value {
            Value::InlineTable(table) => vec![table],
            Value::Array(list) => list.iter().flat_map(inline).collect(),
            _ => Vec::new(),
        }
    }
    match item {
        Item::None => Vec::new(),
        Item::Table(table) => vec![table],
        Item::ArrayOfTables(list) => list.iter().map(|table| table as _).collect(),
        Item::Value(value) => inline(value),
    }
}

type Wrong = (Option<std::ops::Range<usize>>, String);

fn provider(name: &str, item: &Item) -> Result<Provider, Wrong> {
    let wrong = |reason: &str| (None, reason.to_owned());
    let known = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    if !(1..=32).contains(&name.len()) || !name.bytes().all(known) {
        return Err(wrong("The name may have up to 32 of a-z, 0-9 and -."));
    }
    let entries = item
        .as_table_like()
        .ok_or_else(|| wrong("This has to be a table."))?;
    let mut read = Provider {
        name: name.into(),
        label: name.into(),
        issuer: String::new(),
        client_id: String::new(),
        credential: String::new(),
        scopes: vec!["openid".into(), "profile".into()],
        groups_claim: "groups".into(),
        administrators: Vec::new(),
        viewers: Vec::new(),
    };
    for (key, value) in entries.iter() {
        let wrong = |reason: &str| {
            let span = entries.key(key).and_then(|key| key.span()).or(value.span());
            (span, format!("{key}: {reason}"))
        };
        let text = || {
            let text = value.as_str().filter(|text| plain(text));
            let text = text.ok_or_else(|| wrong("This has to be a text in quotes."));
            text.map(str::to_owned)
        };
        let list = || {
            let list = value.as_array().and_then(|list| {
                let texts = list
                    .iter()
                    .map(|text| text.as_str().filter(|text| plain(text)));
                texts.map(|text| text.map(str::to_owned)).collect()
            });
            list.ok_or_else(|| wrong("This has to be a list of texts in quotes."))
        };
        match key {
            "name" => read.label = text()?,
            "issuer" => {
                read.issuer = text()?;
                if !valid_address(&read.issuer) || read.issuer.contains('?') {
                    return Err(wrong("This has to be an https:// address without ? and #."));
                }
            }
            "client_id" => read.client_id = text()?,
            "client_secret" => {
                let text = text()?;
                let name = text
                    .strip_prefix(CREDENTIAL)
                    .filter(|name| valid_credential(name));
                // It may be the secret itself, so nothing repeats it.
                let reason = "This has to be \"credential:NAME\", never the secret itself.";
                read.credential = name.ok_or_else(|| wrong(reason))?.into();
            }
            "scopes" => {
                read.scopes = list()?;
                if !read.scopes.iter().any(|scope| scope == "openid") {
                    return Err(wrong("“openid” is missing."));
                }
                if read.scopes.iter().any(|scope| scope.contains(' ')) {
                    return Err(wrong("Each scope is a text of its own."));
                }
            }
            "groups_claim" => read.groups_claim = text()?,
            "administrators" => read.administrators = list()?,
            "viewers" => read.viewers = list()?,
            _ => return Err(wrong("Zino does not know this.")),
        }
    }
    for (value, key) in [
        (&read.issuer, "issuer"),
        (&read.client_id, "client_id"),
        (&read.credential, "client_secret"),
    ] {
        if value.is_empty() {
            return Err(wrong(&format!("“{key}” is missing.")));
        }
    }
    if read.administrators.is_empty() && read.viewers.is_empty() {
        return Err(wrong(
            "Name groups in “administrators” or “viewers”, or nobody has access.",
        ));
    }
    Ok(read)
}

fn plain(text: &str) -> bool {
    (1..=256).contains(&text.len()) && !text.chars().any(char::is_control)
}

/// An address that Zino may ask: `https`, without a user, a fragment or anything to be quoted.
pub fn valid_address(address: &str) -> bool {
    let rest = address.strip_prefix("https://").unwrap_or_default();
    let host = rest.split(['/', '?']).next().unwrap_or_default();
    let safe = |byte: u8| byte.is_ascii_graphic() && !b"\"'\\#<>^`{|}".contains(&byte);
    !host.is_empty() && !host.contains('@') && address.len() <= 1024 && address.bytes().all(safe)
}

fn valid_credential(name: &str) -> bool {
    let known = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
    (1..=64).contains(&name.len()) && !name.starts_with('.') && name.bytes().all(known)
}

impl File {
    /// The file of the host, which also says who may sign in.
    pub fn read_host(text: &str) -> Self {
        let mut file = Self::read_tables(text, &TABLES);
        for problem in SignIn::read(text).problems {
            file.add(problem);
        }
        file
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const HOME: &str = r#"
[sign_in]
linux_accounts = false

[oidc.home]
name = "Home"
issuer = "https://id.example/realms/home"
client_id = "zino"
client_secret = "credential:oidc"
administrators = ["nas-admins"]
viewers = ["nas-viewers", "/family"]
"#;

    fn with(line: &str) -> String {
        let key = line.split(' ').next().unwrap();
        let rest = HOME
            .lines()
            .filter(|old| !old.starts_with(&format!("{key} =")));
        format!("{}\n{line}\n", rest.collect::<Vec<_>>().join("\n"))
    }

    #[test]
    fn a_provider_beside_or_instead_of_linux_accounts() {
        let found = SignIn::read(HOME);
        assert_eq!(found.problems, []);
        assert!(!found.linux_accounts);
        let [home] = found.providers.as_slice() else {
            panic!("{found:?}");
        };
        assert_eq!((home.name.as_str(), home.label.as_str()), ("home", "Home"));
        assert_eq!(home.credential, "oidc");
        assert_eq!(home.scopes, ["openid", "profile"]);
        assert_eq!(home.groups_claim, "groups");
        let beside = SignIn::read(&HOME.replace("false", "true"));
        assert!(beside.linux_accounts && beside.providers.len() == 1);
        for nothing in ["", "[appearance]\ntheme = \"nord\"\n", "[sign_in]\n"] {
            let found = SignIn::read(nothing);
            assert!(
                found.linux_accounts && found.providers.is_empty(),
                "{nothing}"
            );
        }
        assert_eq!(File::read_host(HOME).problems, []);
        // In the file of a person the same is a mistake.
        assert_eq!(File::read(HOME).problems.len(), 2);
    }

    #[test]
    fn a_mistake_never_opens_another_way() {
        for text in [
            "[sign_in]\nlinux_accounts = \"no\"",
            "[sign_in]\nlinux_account = false",
            "sign_in = 3",
            // No TOML, but it tried to say something about signing in.
            "[sign_in]\nlinux_accounts = false\n[oidc.home",
            "[oidc.home]\nissuer = \"https://id.example\nlinux_accounts",
        ] {
            assert!(!SignIn::read(text).linux_accounts, "{text}");
        }
        let long = format!("{HOME}#{}", "x".repeat(MAX_SIZE));
        let long = SignIn::read(&long);
        assert!(long.providers.is_empty() && long.problems.len() == 1);
        // A broken theme does not lock everybody out.
        assert!(SignIn::read("[appearance\ntheme = 1").linux_accounts);
    }

    #[test]
    fn a_restriction_in_the_wrong_place_counts_and_is_named() {
        for (text, line) in [
            ("[sign-in]\nlinux_accounts = false", 2),
            ("[signin]\nlinux_account = false", 1),
            ("\nlinux_accounts = false", 2),
            ("[sign_in.x]\nlinux_accounts = false", 1),
            ("sign_in = { x = { linux_accounts = false } }", 1),
            ("[[sign_in]]\nlinux_accounts = false", 1),
            ("[appearance]\nx = [[{ linux_accounts = false }]]", 2),
            ("[[other]]\n[[other.x]]\n\"linux\\u005faccounts\" = 0", 3),
            ("[oidc.home]\nlinux_accounts = false", 2),
            // One right line does not open what another one closes.
            ("[sign_in]\nother = 1\nlinux_accounts = true", 2),
            (
                "[sign_in]\nlinux_accounts = true\n[x]\nlinux_accounts = true",
                4,
            ),
        ] {
            let found = SignIn::read(text);
            assert!(!found.linux_accounts, "{text}");
            let lines = found.problems.iter().map(|problem| problem.line);
            assert!(lines.clone().any(|at| at == Some(line)), "{text} {found:?}");
        }
        for text in [
            "# linux_accounts = false",
            "[sign_in]\n# linux_accounts = false",
            "[appearance]\ntheme = \"linux_accounts = false\"",
        ] {
            let found = SignIn::read(text);
            assert!(found.linux_accounts && found.problems.is_empty(), "{text}");
        }
    }

    #[test]
    fn a_provider_in_the_wrong_place_is_named_once() {
        for text in [
            HOME.replace("oidc.home", "odic.home"),
            HOME.replace("oidc.home", "home"),
        ] {
            let found = SignIn::read(&text);
            assert!(found.providers.is_empty() && !found.linux_accounts);
            assert_eq!(found.problems.len(), 1, "{found:?}");
            assert_eq!(found.problems[0].line, Some(7));
        }
    }

    /// A TOML value with tables and lists, and in one of them `linux_accounts = false`.
    fn hidden() -> impl Strategy<Value = String> {
        let wrap = (
            "[a-z_-]{1,8}|oidc|sign_in",
            "[a-z]{1,8}",
            "true|3|\"x\"",
            0..3,
        );
        let wraps = prop::collection::vec(wrap, 0..6);
        wraps.prop_map(|wraps| {
            let inner = "{ linux_accounts = false }".to_owned();
            wraps
                .into_iter()
                .fold(inner, |inner, (key, beside, value, form)| match form {
                    0 => format!("[{value}, {inner}]"),
                    1 => format!("{{ \"{key}\" = {inner} }}"),
                    _ => format!("{{ \"1{beside}\" = {value}, \"{key}\" = {inner} }}"),
                })
        })
    }

    proptest! {
        #[test]
        fn no_place_of_a_restriction_leaves_linux_accounts_open(
            table in "[A-Za-z_-]{1,10}|oidc|sign_in|appearance|sign-in",
            key in "[a-z_-]{1,10}|linux_accounts",
            value in hidden(),
            before in "(# x\n)?(linux_accounts = (true|false)\n)?",
            form in 0..4,
        ) {
            let text = match form {
                0 => format!("{before}\"{table}\" = {value}"),
                1 => format!("{before}[\"{table}\"]\n\"{key}\" = {value}"),
                2 => format!("{before}[[\"{table}\"]]\n\"{key}\" = {value}"),
                _ => format!("{before}[\"{table}\".\"{key}\"]\nlinux_accounts = false"),
            };
            prop_assume!(Document::parse(text.as_str()).is_ok());
            let found = SignIn::read(&text);
            prop_assert!(!found.linux_accounts, "{}", text);
            let right = form == 0 && table == "sign_in" && value == "{ linux_accounts = false }";
            let named = found.problems.iter().any(|problem| problem.line.is_some());
            prop_assert!(named || right, "{}", text);
        }
    }

    #[test]
    fn a_provider_with_a_mistake_is_left_out_and_named() {
        for line in [
            "issuer = \"http://id.example\"",
            "issuer = \"https://\"",
            "issuer = \"https://a@id.example\"",
            "issuer = \"https://id.example/?x\"",
            "issuer = \"https://id.example/#x\"",
            "issuer = \"https://id.example/\\\"\"",
            "issuer = 3",
            "client_id = \"\"",
            "client_secret = \"opensesame\"",
            "client_secret = \"credential:../shadow\"",
            "client_secret = \"credential:\"",
            "scopes = [\"profile\"]",
            "scopes = [\"openid profile\"]",
            "groups_claim = []",
            "administrators = \"nas-admins\"",
            "viewers = [1]",
            "viewer = [\"nas-viewers\"]",
        ] {
            let found = SignIn::read(&with(line));
            assert!(found.providers.is_empty(), "{line}");
            assert_eq!(found.problems.len(), 1, "{line}");
            let problem = &found.problems[0];
            assert!(problem.line.is_some(), "{line}");
            assert!(!problem.text.contains("opensesame"));
            assert!(!found.linux_accounts, "still only OIDC");
        }
        for key in ["issuer", "client_id", "client_secret"] {
            let without = HOME.lines().filter(|line| !line.starts_with(key));
            let found = SignIn::read(&without.collect::<Vec<_>>().join("\n"));
            assert!(found.problems[0].text.contains(key), "{key}");
        }
        let nobody = HOME.replace("administrators", "#").replace("viewers", "#");
        assert!(SignIn::read(&nobody).providers.is_empty());
        for name in ["Home", "a.b", "\"\"", "\"../x\"", "callback/x"] {
            let named = HOME.replace("oidc.home", &format!("oidc.{name}"));
            assert!(SignIn::read(&named).providers.is_empty(), "{name}");
        }
    }
}
