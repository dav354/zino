//! Accounts and groups by number, as `getent` lists them from every source of the host.

use crate::acl::{Asker, ENTER, Permissions, READ, WRITE};
use crate::zpool::{Capture, ReadError};

/// Numbers from here to [`NOBODY`] belong to people; those below to the system.
const FIRST: u32 = 1000;
const NOBODY: u32 = 65534;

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
        let text = std::str::from_utf8(text).map_err(|_| ReadError::InvalidOutput)?;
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
            let member = |group: &&Entry| group.group.split(',').any(|member| member == who);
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
}
