//! Who owns the top directory of a filesystem and what its mode allows.

use serde::{Deserialize, Serialize};

use super::Target;

/// Set-user-ID means nothing on a directory. The other bits decide who can write to a share.
const MODE: u32 = 0o3777;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Directory {
    pub dataset: Target,
    pub mountpoint: String,
    pub before: Owner,
    pub after: Owner,
}

impl Directory {
    /// The kernel reads the highest number as "leave it".
    pub fn supported(&self) -> bool {
        self.before != self.after
            && self.after.mode & !MODE == 0
            && self.after.uid != u32::MAX
            && self.after.gid != u32::MAX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_changes_to_plain_permissions_are_supported() {
        let before = Owner {
            uid: 0,
            gid: 0,
            mode: 0o755,
        };
        let to = |after| Directory {
            dataset: Target {
                name: "tank".into(),
                guid: "1".into(),
            },
            mountpoint: "/tank".into(),
            before,
            after,
        };
        assert!(!to(before).supported());
        assert!(
            to(Owner {
                uid: 1000,
                ..before
            })
            .supported()
        );
        let mode = |mode| to(Owner { mode, ..before }).supported();
        assert!(mode(0o3770));
        assert!(!mode(0o4755) && !mode(0o10755));
        let nobody = u32::MAX;
        assert!(
            !to(Owner {
                uid: nobody,
                ..before
            })
            .supported()
        );
        assert!(
            !to(Owner {
                gid: nobody,
                ..before
            })
            .supported()
        );
    }
}
