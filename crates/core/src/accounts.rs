//! Accounts and groups by number, as `getent` lists them from every source of the host.

use serde::{Deserialize, Serialize};

use crate::acl::{Asker, ENTER, Permissions, READ, WRITE};
use crate::format::quote;
use crate::query::{GPASSWD, GROUPADD, USERADD};
use crate::zpool::{Capture, ReadError};

/// Numbers from here to [`NOBODY`] belong to people; those below to the system.
const FIRST: u32 = 1000;
const NOBODY: u32 = 65534;

/// Groups whose members can become root wherever software finds them, whatever their number.
/// The sudoers file of Ubuntu names `admin`, which does not exist there.
const LIKE_ROOT: [&str; 10] = [
    "admin",
    "disk",
    "docker",
    "incus",
    "incus-admin",
    "libvirt",
    "lxd",
    "shadow",
    "sudo",
    "wheel",
];

/// What someone who signed in may do (ADR 0049).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Everything the helper was granted.
    Administrator,
    /// Only look.
    Viewer,
}

/// Someone who signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Person {
    pub name: String,
    pub role: Role,
}

/// Longer than any name of a Linux account, also with the domain of a directory service.
pub const MAX_ACCOUNT_NAME: usize = 256;

/// Whether `name` can be the name of an account at all.
pub fn valid_account_name(name: &str) -> bool {
    (1..=MAX_ACCOUNT_NAME).contains(&name.len()) && !name.chars().any(char::is_control)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    id: u32,
    name: String,
    /// The primary group of an account, or the members of a group.
    group: String,
}

/// Names by number. Of several names for one number the first counts, as everywhere else.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names(Vec<Entry>);

impl Names {
    /// The output of `getent passwd` or `getent group`.
    pub fn parse(capture: Capture<'_>) -> Result<Self, ReadError> {
        let (text, _) = capture.complete()?;
        // Only the comment of an account may be in another encoding.
        let text = String::from_utf8_lossy(text);
        let entry = |line: &str| {
            let mut fields = line.split(':');
            let name = fields.next().filter(|name| !name.is_empty())?;
            Some(Entry {
                name: name.to_owned(),
                id: fields.nth(1)?.parse().ok()?,
                group: fields.next()?.to_owned(),
            })
        };
        let entries: Option<Vec<_>> = text.lines().map(entry).collect();
        entries.map(Self).ok_or(ReadError::InvalidOutput)
    }

    pub fn name(&self, id: u32) -> Option<&str> {
        let found = self.0.iter().find(|known| known.id == id);
        found.map(|known| known.name.as_str())
    }

    fn find(&self, name: &str) -> Option<&Entry> {
        self.0.iter().find(|known| known.name == name)
    }

    /// The name with its number, or the number alone.
    pub fn label(&self, id: u32) -> String {
        match self.name(id) {
            Some(name) => format!("{name} ({id})"),
            None => id.to_string(),
        }
    }

    /// The number of an account that belongs to a person.
    pub fn person(&self, name: &str) -> Option<u32> {
        // No command may take it for an option.
        let found = self.find(name).filter(|_| !name.starts_with('-'))?;
        (FIRST..NOBODY).contains(&found.id).then_some(found.id)
    }

    /// The accounts that a group lists. Those whose primary group it is are not among them.
    pub fn members(&self, group: &str) -> Vec<&str> {
        let listed = self.find(group).map_or("", |found| found.group.as_str());
        listed.split(',').filter(|name| !name.is_empty()).collect()
    }

    /// Whether `account` is in `group` of this list, also as its primary group.
    pub fn has(&self, group: &str, users: &Self, account: &str) -> bool {
        let primary = users.find(account).map(|found| found.group.as_str());
        let own = |found: &Entry| primary == Some(found.id.to_string().as_str());
        self.members(group).contains(&account) || self.find(group).is_some_and(own)
    }

    /// Root, then everyone who is not a part of the system.
    pub fn people(&self) -> Vec<u32> {
        let mut people: Vec<_> = self
            .0
            .iter()
            .map(|known| known.id)
            .filter(|id| *id == 0 || (FIRST..NOBODY).contains(id))
            .collect();
        people.sort_unstable();
        people.dedup();
        people
    }
}

/// Whether `account` is in one of [`LIKE_ROOT`]. The number counts, whatever other name it has.
pub fn can_become_root(users: &Names, groups: &Names, account: &str) -> bool {
    let all = || groups.0.iter();
    let like_root = |id| all().any(|group| group.id == id && LIKE_ROOT.contains(&&*group.name));
    let primary = users
        .find(account)
        .and_then(|found| found.group.parse().ok());
    let listed = |group: &&Entry| group.group.split(',').any(|name| name == account);
    let further = all().filter(listed).map(|group| group.id);
    primary.into_iter().chain(further).any(like_root)
}

/// Whether the permissions of a directory let an account, or a `@group`, read and write.
/// `None` for a name that is not listed.
pub fn allowed(
    users: &Names,
    groups: &Names,
    directory: &Permissions,
    who: &str,
) -> Option<(bool, bool)> {
    let (uid, belongs) = match who.strip_prefix('@') {
        Some(group) => (None, vec![groups.find(group)?.id]),
        None => {
            let account = users.find(who)?;
            let member = |group: &&Entry| groups.members(&group.name).contains(&who);
            let further = groups.0.iter().filter(member).map(|group| group.id);
            let primary = account.group.parse().ok();
            (
                Some(account.id),
                primary.into_iter().chain(further).collect(),
            )
        }
    };
    let asker = Asker {
        uid,
        groups: &belongs,
    };
    // Entering a directory needs its search bit.
    let may = |want| directory.permit(asker, want | ENTER);
    Some((may(READ), may(WRITE)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeopleAction {
    /// Without a password or a login shell, and with a group of its own.
    CreateAccount,
    CreateGroup,
    Join,
    Leave,
}

impl PeopleAction {
    pub fn name(self) -> &'static str {
        match self {
            Self::CreateAccount => "create_account",
            Self::CreateGroup => "create_group",
            Self::Join => "join",
            Self::Leave => "leave",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeopleRefused {
    Name,
    Taken,
    NoPerson,
    /// See [`Reason::SystemGroup`](crate::reason::Reason::SystemGroup).
    SystemGroup,
    Unchanged,
}

/// One change to the accounts and groups of the host (ADR 0047).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeoplePlan {
    pub action: PeopleAction,
    /// Of the new account or group, or of the member.
    pub name: String,
    /// The number of the member.
    pub uid: Option<u32>,
    /// The group it joins or leaves.
    pub group: Option<(String, u32)>,
}

/// What `useradd` takes everywhere, without names that look like a number or an option.
fn new_name(name: &str) -> bool {
    let first = |byte: u8| byte.is_ascii_lowercase() || byte == b'_';
    let other = |byte: u8| first(byte) || byte.is_ascii_digit() || byte == b'-';
    name.len() <= 32 && name.bytes().next().is_some_and(first) && name.bytes().all(other)
}

impl PeoplePlan {
    pub fn inspect(
        users: &Names,
        groups: &Names,
        action: PeopleAction,
        name: &str,
        group: Option<&str>,
    ) -> Result<Self, PeopleRefused> {
        let plan = |uid, group| Self {
            action,
            name: name.into(),
            uid,
            group,
        };
        if let PeopleAction::CreateAccount | PeopleAction::CreateGroup = action {
            if group.is_some() || !new_name(name) {
                return Err(PeopleRefused::Name);
            }
            if LIKE_ROOT.contains(&name) {
                return Err(PeopleRefused::SystemGroup);
            }
            // An account gets a group of the same name.
            if users.find(name).is_some() || groups.find(name).is_some() {
                return Err(PeopleRefused::Taken);
            }
            return Ok(plan(None, None));
        }
        let group = group.ok_or(PeopleRefused::Name)?;
        let uid = users.person(name).ok_or(PeopleRefused::NoPerson)?;
        let gid = groups
            .person(group)
            .filter(|_| !LIKE_ROOT.contains(&group))
            .ok_or(PeopleRefused::SystemGroup)?;
        // It decides about the files of that account.
        if action == PeopleAction::Join && users.find(group).is_some() {
            return Err(PeopleRefused::SystemGroup);
        }
        let possible = match action {
            // Only an entry in the group can end.
            PeopleAction::Leave => groups.members(group).contains(&name),
            _ => !groups.has(group, users, name),
        };
        possible
            .then(|| plan(Some(uid), Some((group.into(), gid))))
            .ok_or(PeopleRefused::Unchanged)
    }

    /// Whether the host is as this plan wants it.
    pub fn done(&self, users: &Names, groups: &Names) -> bool {
        let member = |(group, _): &(String, u32)| groups.members(group).contains(&&*self.name);
        match self.action {
            PeopleAction::CreateAccount => users.person(&self.name).is_some(),
            PeopleAction::CreateGroup => groups.person(&self.name).is_some(),
            PeopleAction::Join => self.group.as_ref().is_some_and(member),
            PeopleAction::Leave => !self.group.as_ref().is_some_and(member),
        }
    }

    /// The native program and its arguments.
    pub fn command(&self) -> (&'static str, Vec<String>) {
        let name = self.name.as_str();
        let group = self.group.as_ref().map_or("", |(group, _)| group);
        let (program, args) = match self.action {
            PeopleAction::CreateAccount => {
                (USERADD, vec!["-M", "-s", "/usr/sbin/nologin", "-U", name])
            }
            PeopleAction::CreateGroup => (GROUPADD, vec![name]),
            PeopleAction::Join => (GPASSWD, vec!["-a", name, group]),
            PeopleAction::Leave => (GPASSWD, vec!["-d", name, group]),
        };
        (program, args.into_iter().map(str::to_owned).collect())
    }

    /// The same as a line for a terminal.
    pub fn shown(&self) -> String {
        let (program, args) = self.command();
        let args: String = args.iter().map(|arg| format!(" {}", quote(arg))).collect();
        format!("{program}{args}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::Owner;

    fn parse(text: &str) -> Result<Names, ReadError> {
        Names::parse(Capture::Success {
            stdout: text.as_bytes(),
            stderr: b"",
        })
    }

    #[test]
    fn a_group_like_root_counts_however_someone_belongs_to_it() {
        let users = parse("anna:x:1000:27::/:/bin/sh\nben:x:1001:100::/:/bin/sh\n").unwrap();
        let groups = |text| parse(text).unwrap();
        for (listed, account, expected) in [
            ("sudo:x:27:\n", "anna", true),
            ("sudo:x:27:\n", "ben", false),
            ("sudo:x:27:kim,ben\n", "ben", true),
            ("sudo:x:27:benno\n", "ben", false),
            ("docker:x:990:ben\nusers:x:100:\n", "ben", true),
            ("users:x:100:ben\n", "ben", false),
            // Another name for the same number, and a second entry from a directory service.
            ("admins:x:27:ben\nsudo:x:27:\n", "ben", true),
            ("sudo:x:27:\nsudo:x:27:ben\n", "ben", true),
        ] {
            let found = can_become_root(&users, &groups(listed), account);
            assert_eq!(found, expected, "{listed} {account}");
        }
    }

    #[test]
    fn only_root_and_people_are_offered_but_everyone_has_a_name() {
        let text = "root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1::/:/bin/false\n\
                    ben:x:1001:100::/home/ben:/bin/sh\nanna:x:1000:100::/:/bin/sh\n\
                    twin:x:1000:100::/:/bin/sh\nnobody:x:65534:65534::/:/bin/false\n";
        let names = parse(text).unwrap();
        assert_eq!(names.people(), [0, 1000, 1001]);
        assert_eq!(names.name(1000), Some("anna"));
        assert_eq!(names.label(1), "daemon (1)");
        assert_eq!(names.label(4711), "4711");
        assert_eq!(
            parse("users:x:100:anna,ben\n").unwrap().name(100),
            Some("users")
        );
        let latin = Capture::Success {
            stdout: b"ben:x:1001:100:J\xfcrgen:/:/bin/sh\n",
            stderr: b"",
        };
        assert_eq!(Names::parse(latin).unwrap().name(1001), Some("ben"));
        for broken in ["root", "root:x:0", "root:x:zero:", ":x:0:"] {
            assert_eq!(parse(broken), Err(ReadError::InvalidOutput), "{broken}");
        }
    }

    #[test]
    fn the_permissions_of_a_directory_are_read_for_accounts_and_groups() {
        let users = parse("anna:x:1000:100::/:/bin/sh\nben:x:1001:1100::/:/bin/sh\nkim:x:1002:100::/:/bin/sh\nlea:x:1003:100::/:/bin/sh\n").unwrap();
        let groups = parse("users:x:100:\nfamily:x:1100:kim,leander\n").unwrap();
        let directory = |mode| Permissions {
            owner: Owner {
                uid: 1000,
                gid: 1100,
                mode,
            },
            acl: None,
            inherited: None,
        };
        let may = |mode, who| allowed(&users, &groups, &directory(mode), who);
        // Owner, primary group, further group, and nobody of these.
        for (who, wanted) in [
            ("anna", (true, true)),
            ("ben", (true, false)),
            ("kim", (true, false)),
            ("@family", (true, false)),
            ("lea", (false, false)),
            ("@users", (false, false)),
        ] {
            assert_eq!(may(0o2750, who), Some(wanted), "{who}");
        }
        assert_eq!(may(0o077, "anna"), Some((false, false)));
        assert_eq!(may(0o706, "lea"), Some((false, false)));
        assert_eq!(may(0o707, "lea"), Some((true, true)));
        assert_eq!((may(0o777, "eve"), may(0o777, "@eve")), (None, None));
    }

    #[test]
    fn only_new_names_and_groups_of_people_can_change() {
        use PeopleAction::*;
        let users = parse(
            "root:x:0:0::/:/bin/sh\nmail:x:8:8::/:/bin/sh\nanna:x:1000:1000::/:/bin/sh\n\
             ben:x:1001:1100::/:/bin/sh\nkim:x:1002:1002::/:/bin/sh\n",
        )
        .unwrap();
        let groups = parse(
            "root:x:0:\nsudo:x:27:anna\nanna:x:1000:\nfamily:x:1100:anna,kimmy\n\
             docker:x:1200:anna\nnogroup:x:65534:\n",
        )
        .unwrap();
        let long = "a".repeat(33);
        let plan = |action, name, group| PeoplePlan::inspect(&users, &groups, action, name, group);
        for action in [CreateAccount, CreateGroup] {
            for name in ["", "-a", "7up", "Anna", "a b", "a:b", "ä", &long] {
                assert_eq!(plan(action, name, None), Err(PeopleRefused::Name), "{name}");
            }
            for name in ["anna", "family", "mail"] {
                assert_eq!(
                    plan(action, name, None),
                    Err(PeopleRefused::Taken),
                    "{name}"
                );
            }
            for name in LIKE_ROOT {
                let refused = plan(action, name, None);
                assert_eq!(refused, Err(PeopleRefused::SystemGroup), "{name}");
            }
            assert_eq!(
                plan(action, "eve", Some("family")),
                Err(PeopleRefused::Name)
            );
            for name in ["eve", "_e-7", &long[1..]] {
                assert_eq!(plan(action, name, None).unwrap().name, name);
            }
        }
        for action in [Join, Leave] {
            for (name, group, refused) in [
                ("anna", None, PeopleRefused::Name),
                ("root", Some("family"), PeopleRefused::NoPerson),
                ("mail", Some("family"), PeopleRefused::NoPerson),
                ("eve", Some("family"), PeopleRefused::NoPerson),
                ("anna", Some("sudo"), PeopleRefused::SystemGroup),
                ("anna", Some("docker"), PeopleRefused::SystemGroup),
                ("anna", Some("nogroup"), PeopleRefused::SystemGroup),
                ("anna", Some("nothing"), PeopleRefused::SystemGroup),
            ] {
                assert_eq!(plan(action, name, group), Err(refused), "{name} {group:?}");
            }
        }
        // Ben is there with his primary group, which only another account tool changes.
        for (name, joins, leaves) in [
            ("anna", false, true),
            ("ben", false, false),
            ("kim", true, false),
        ] {
            assert_eq!(plan(Join, name, Some("family")).is_ok(), joins, "{name}");
            assert_eq!(plan(Leave, name, Some("family")).is_ok(), leaves, "{name}");
        }
        // The group of a single account.
        let private = plan(Join, "ben", Some("anna"));
        assert_eq!(private, Err(PeopleRefused::SystemGroup));
        assert_eq!(groups.members("family"), ["anna", "kimmy"]);
        assert!(groups.members("anna").is_empty());
    }

    #[test]
    fn a_plan_names_its_command_and_knows_when_it_is_done() {
        use PeopleAction::*;
        let (users, groups) = ("anna:x:1000:1000::/:/bin/sh\n", "family:x:1100:\n");
        let plan = |action, name, group| {
            let users = parse(users).unwrap();
            let groups = parse("family:x:1100:\nold:x:1101:anna\n").unwrap();
            PeoplePlan::inspect(&users, &groups, action, name, group).unwrap()
        };
        for (plan, shown, users_after, groups_after) in [
            (
                plan(CreateAccount, "eve", None),
                "/usr/sbin/useradd -M -s /usr/sbin/nologin -U eve",
                "eve:x:1001:1001::/:/bin/sh\n",
                groups,
            ),
            (
                plan(CreateGroup, "team", None),
                "/usr/sbin/groupadd team",
                users,
                "team:x:1101:\n",
            ),
            (
                plan(Join, "anna", Some("family")),
                "/usr/bin/gpasswd -a anna family",
                users,
                "family:x:1100:anna\n",
            ),
            (
                plan(Leave, "anna", Some("old")),
                "/usr/bin/gpasswd -d anna old",
                users,
                "old:x:1101:\n",
            ),
        ] {
            assert_eq!(plan.shown(), shown);
            let after = (parse(users_after).unwrap(), parse(groups_after).unwrap());
            assert!(plan.done(&after.0, &after.1), "{shown}");
            let before = (parse(users).unwrap(), parse("old:x:1101:anna\n").unwrap());
            assert!(!plan.done(&before.0, &before.1), "{shown}");
            // The log names it like the protocol.
            let name = serde_json::to_value(plan.action).unwrap();
            assert_eq!(name, plan.action.name());
        }
    }
}
