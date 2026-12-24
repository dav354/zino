//! Accounts and groups by number, as `getent` lists them from every source of the host.

use crate::zpool::{Capture, ReadError};

/// Numbers from here to [`NOBODY`] belong to people; those below to the system.
const FIRST: u32 = 1000;
const NOBODY: u32 = 65534;

/// Names by number. Of several names for one number the first counts, as everywhere else.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names(Vec<(u32, String)>);

impl Names {
    /// The output of `getent passwd` or `getent group`.
    pub fn parse(capture: Capture<'_>) -> Result<Self, ReadError> {
        let (text, _) = capture.complete()?;
        let text = std::str::from_utf8(text).map_err(|_| ReadError::InvalidOutput)?;
        let entry = |line: &str| {
            let mut fields = line.split(':');
            let name = fields.next().filter(|name| !name.is_empty())?;
            Some((fields.nth(1)?.parse().ok()?, name.to_owned()))
        };
        let entries: Option<Vec<_>> = text.lines().map(entry).collect();
        entries.map(Self).ok_or(ReadError::InvalidOutput)
    }

    pub fn name(&self, id: u32) -> Option<&str> {
        let found = self.0.iter().find(|(known, _)| *known == id);
        found.map(|(_, name)| name.as_str())
    }

    /// The name with its number, or the number alone.
    pub fn label(&self, id: u32) -> String {
        match self.name(id) {
            Some(name) => format!("{name} ({id})"),
            None => id.to_string(),
        }
    }

    /// Root, then everyone who is not a part of the system.
    pub fn people(&self) -> Vec<u32> {
        let mut people: Vec<_> = self
            .0
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| *id == 0 || (FIRST..NOBODY).contains(id))
            .collect();
        people.sort_unstable();
        people.dedup();
        people
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        for broken in ["root", "root:x:zero:", ":x:0:"] {
            assert_eq!(parse(broken), Err(ReadError::InvalidOutput), "{broken}");
        }
    }
}
