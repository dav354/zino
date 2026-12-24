//! POSIX ACLs in the form that the kernel keeps in `system.posix_acl_access`.

use std::collections::BTreeMap;

use crate::change::Owner;

pub const READ: u8 = 4;
pub const WRITE: u8 = 2;
/// Enter a directory or run a file.
pub const ENTER: u8 = 1;

const VERSION: [u8; 4] = [2, 0, 0, 0];
const OWNER: u8 = 0x01;
const USER: u8 = 0x02;
const OWNING_GROUP: u8 = 0x04;
const GROUP: u8 = 0x08;
const MASK: u8 = 0x10;
const OTHERS: u8 = 0x20;

/// What the mode of a file does not say: with an ACL its group bits show the mask.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Acl {
    /// What the owning group may do.
    pub group: u8,
    /// Limits every entry but those of the owner and of others.
    pub mask: Option<u8>,
    pub users: BTreeMap<u32, u8>,
    pub groups: BTreeMap<u32, u8>,
}

impl Acl {
    /// `None` for anything that the kernel does not write for a file with this mode.
    pub fn parse(bytes: &[u8], mode: u32) -> Option<Self> {
        let (entries, rest) = bytes.strip_prefix(&VERSION)?.as_chunks::<8>();
        let mut acl = Self::default();
        let mut single = BTreeMap::new();
        for entry in entries {
            let &[tag, 0, permissions @ 0..=7, 0, a, b, c, d] = entry else {
                return None;
            };
            let id = u32::from_le_bytes([a, b, c, d]);
            let twice = match tag {
                USER => acl.users.insert(id, permissions),
                GROUP => acl.groups.insert(id, permissions),
                OWNER | OWNING_GROUP | MASK | OTHERS => single.insert(tag, permissions),
                _ => return None,
            };
            if twice.is_some() {
                return None;
            }
        }
        acl.group = *single.get(&OWNING_GROUP)?;
        acl.mask = single.get(&MASK).copied();
        let named = !acl.users.is_empty() || !acl.groups.is_empty();
        let shown = [
            (*single.get(&OWNER)?, 6),
            (acl.mask.unwrap_or(acl.group), 3),
            (*single.get(&OTHERS)?, 0),
        ];
        let sound = rest.is_empty()
            && (acl.mask.is_some() || !named)
            && shown
                .iter()
                .all(|(value, shift)| *value == bits(mode, *shift));
        sound.then_some(acl)
    }

    /// What an entry is worth under the mask.
    pub fn effective(&self, permissions: u8) -> u8 {
        permissions & self.mask.unwrap_or(7)
    }
}

/// Three bits of a mode.
pub fn bits(mode: u32, shift: u32) -> u8 {
    (mode >> shift & 7) as u8
}

/// Who asks: an account with all of its groups, or the other members of one group.
#[derive(Debug, Clone, Copy)]
pub struct Asker<'a> {
    pub uid: Option<u32>,
    pub groups: &'a [u32],
}

/// Everything that decides who may use a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permissions {
    pub owner: Owner,
    pub acl: Option<Acl>,
}

impl Permissions {
    /// Whether the kernel lets `asker` do everything in `want`. The first class that fits
    /// decides, and of several groups one has to allow it all.
    pub fn permit(&self, asker: Asker<'_>, want: u8) -> bool {
        let Owner { uid, gid, mode } = self.owner;
        let enough = |permissions: u8| permissions & want == want;
        let plain = Acl {
            group: bits(mode, 3),
            ..Acl::default()
        };
        let acl = self.acl.as_ref().unwrap_or(&plain);
        if asker.uid == Some(uid) {
            return enough(bits(mode, 6));
        }
        if let Some(named) = asker.uid.and_then(|uid| acl.users.get(&uid)) {
            return enough(acl.effective(*named));
        }
        let own = asker.groups.contains(&gid).then_some(acl.group);
        let named = asker.groups.iter().filter_map(|gid| acl.groups.get(gid));
        let groups: Vec<_> = own.into_iter().chain(named.copied()).collect();
        match groups.is_empty() {
            true => enough(bits(mode, 0)),
            false => groups.into_iter().any(|group| enough(acl.effective(group))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOBODY: u32 = u32::MAX;

    fn raw(entries: &[(u8, u8, u32)]) -> Vec<u8> {
        let entries = entries.iter().flat_map(|(tag, permissions, id)| {
            let id = id.to_le_bytes();
            [*tag, 0, *permissions, 0, id[0], id[1], id[2], id[3]]
        });
        VERSION.into_iter().chain(entries).collect()
    }

    /// `u::rwx,u:1001:rwx,g::r-x,g:1002:r-x,m::r-x,o::---`, so 1001 may not write.
    const ENTRIES: [(u8, u8, u32); 6] = [
        (OWNER, 7, NOBODY),
        (USER, 7, 1001),
        (OWNING_GROUP, 5, NOBODY),
        (GROUP, 5, 1002),
        (MASK, 5, NOBODY),
        (OTHERS, 0, NOBODY),
    ];

    #[test]
    fn an_acl_is_read_only_if_it_fits_the_mode() {
        let acl = Acl::parse(&raw(&ENTRIES), 0o2750).unwrap();
        let expected = Acl {
            group: 5,
            mask: Some(5),
            users: [(1001, 7)].into(),
            groups: [(1002, 5)].into(),
        };
        assert_eq!(acl, expected);
        let simple = raw(&[
            (OWNER, 6, NOBODY),
            (OWNING_GROUP, 4, NOBODY),
            (OTHERS, 0, 0),
        ]);
        assert_eq!(Acl::parse(&simple, 0o640).unwrap().mask, None);

        for mode in [0o650, 0o770, 0o751] {
            assert_eq!(Acl::parse(&raw(&ENTRIES), mode), None, "{mode:o}");
        }
        let without = |tag| ENTRIES.into_iter().filter(move |entry| entry.0 != tag);
        for tag in [OWNER, OWNING_GROUP, MASK, OTHERS] {
            let missing: Vec<_> = without(tag).collect();
            assert_eq!(Acl::parse(&raw(&missing), 0o750), None, "{tag}");
        }
        for more in [
            (USER, 7, 1001),
            (GROUP, 1, 1002),
            (MASK, 5, 0),
            (0x40, 0, 0),
            (USER, 8, 1),
        ] {
            let entries: Vec<_> = ENTRIES.into_iter().chain([more]).collect();
            assert_eq!(Acl::parse(&raw(&entries), 0o750), None, "{more:?}");
        }
        let whole = raw(&ENTRIES);
        assert_eq!(Acl::parse(&whole[..whole.len() - 1], 0o750), None);
        assert_eq!(
            Acl::parse(&[&[1, 0, 0, 0], &whole[4..]].concat(), 0o750),
            None
        );
        assert_eq!(Acl::parse(b"", 0o750), None);
    }

    #[test]
    fn the_first_class_that_fits_decides() {
        let access = |mode, acl: Option<&Acl>| Permissions {
            owner: Owner {
                uid: 1000,
                gid: 100,
                mode,
            },
            acl: acl.cloned(),
        };
        let acl = Acl::parse(&raw(&ENTRIES), 0o750).unwrap();
        let may = |acl, mode, uid, groups: &[u32]| {
            let asker = Asker { uid, groups };
            [READ, WRITE, ENTER].map(|want| access(mode, acl).permit(asker, want))
        };
        let (all, reads, none) = ([true; 3], [true, false, true], [false; 3]);
        for (uid, groups, expected) in [
            (Some(1000), &[][..], all),
            // The mask takes writing away from the entry.
            (Some(1001), &[], reads),
            (Some(1003), &[1002], reads),
            (Some(1003), &[100], reads),
            (Some(1003), &[7], none),
            (None, &[1002], reads),
            (None, &[7], none),
        ] {
            assert_eq!(
                may(Some(&acl), 0o750, uid, groups),
                expected,
                "{uid:?} {groups:?}"
            );
        }
        assert_eq!(
            may(None, 0o705, Some(1003), &[100]),
            none,
            "a group can have less"
        );
        assert_eq!(
            may(None, 0o070, Some(1000), &[100]),
            none,
            "the owner as well"
        );
        assert_eq!(may(None, 0o775, Some(1003), &[100]), all);

        // Two groups that allow half each do not add up.
        let halves = Acl {
            group: 4,
            mask: Some(7),
            groups: [(1002, 2)].into(),
            ..Acl::default()
        };
        let asker = Asker {
            uid: Some(1003),
            groups: &[100, 1002],
        };
        assert!(access(0o770, Some(&halves)).permit(asker, READ));
        assert!(access(0o770, Some(&halves)).permit(asker, WRITE));
        assert!(!access(0o770, Some(&halves)).permit(asker, READ | WRITE));
    }
}
