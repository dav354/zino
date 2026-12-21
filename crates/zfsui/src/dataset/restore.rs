//! The snapshot and the two names a file restore may address (ADR 0025).

use serde::{Deserialize, Serialize};

use super::SnapshotName;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreInput {
    pub snapshot: String,
    pub path: String,
    pub name: String,
}

/// The target is a single basename in the same directory as the source.
#[derive(Debug, PartialEq, Eq)]
pub struct RestoreNames<'a> {
    pub dataset: &'a str,
    pub snapshot: &'a str,
    pub directory: &'a str,
    pub source: &'a str,
    pub target: &'a str,
}

impl RestoreInput {
    pub fn names(&self) -> Option<RestoreNames<'_>> {
        let snapshot = SnapshotName::parse(&self.snapshot)?;
        if matches!(snapshot.component(), "." | "..")
            || self.path.len() >= 4096
            || !self.path.split('/').all(component)
            || !component(&self.name)
        {
            return None;
        }
        let (directory, source) = self.path.rsplit_once('/').unwrap_or((".", &self.path));
        Some(RestoreNames {
            dataset: snapshot.dataset().as_str(),
            snapshot: snapshot.component(),
            directory,
            source,
            target: &self.name,
        })
    }
}

fn component(name: &str) -> bool {
    !matches!(name, "" | "." | ".." | ".zfs")
        && name.len() <= 255
        && !name.contains('/')
        && !name.chars().any(|c| c.is_control() || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(path: &str, name: &str) -> RestoreInput {
        RestoreInput {
            snapshot: "tank/media@daily".into(),
            path: path.into(),
            name: name.into(),
        }
    }

    #[test]
    fn restore_keeps_the_target_in_the_sources_directory() {
        let ordinary = input("dir with spaces/report.txt", "bericht.txt");
        assert_eq!(
            ordinary.names(),
            Some(RestoreNames {
                dataset: "tank/media",
                snapshot: "daily",
                directory: "dir with spaces",
                source: "report.txt",
                target: "bericht.txt",
            })
        );
        assert_eq!(
            input("report.txt", "report.txt").names().unwrap().directory,
            "."
        );
    }

    #[test]
    fn restore_refuses_non_normal_components_and_misleading_names() {
        for path in [
            "",
            "/absolute",
            "../other",
            "a/../other",
            "a/./other",
            "a//file",
            "a/",
            ".zfs/snapshot",
            "x\ny",
        ] {
            assert!(input(path, "file").names().is_none(), "{path:?}");
        }
        for name in [
            "",
            "a/file",
            "/file",
            ".",
            "..",
            ".zfs",
            "file\u{202e}txt",
            "file\0",
        ] {
            assert!(input("file", name).names().is_none(), "{name:?}");
        }
        for snapshot in ["tank/media", "tank/media@..", "tank/media@dir/file"] {
            let mut input = input("file", "file");
            input.snapshot = snapshot.into();
            assert!(input.names().is_none(), "{snapshot:?}");
        }
    }
}
