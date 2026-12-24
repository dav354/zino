//! POSIX ACLs in the form that the kernel keeps in extended attributes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::change::Owner;

/// The attribute with the ACL of a file or directory.
pub const ACCESS: &str = "system.posix_acl_access";
/// The attribute with the ACL that a directory passes on to what is created in it.
pub const DEFAULT: &str = "system.posix_acl_default";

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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Acl {
    /// What the owning group may do.
    pub group: u8,
    /// Limits every entry but those of the owner and of others.
    pub mask: Option<u8>,
    pub users: BTreeMap<u32, u8>,
    pub groups: BTreeMap<u32, u8>,
}

impl Acl {
    /// The mode that the entries result in, and what it does not say. `None` for anything that
    /// the kernel does not write.
    pub fn decode(bytes: &[u8]) -> Option<(u32, Self)> {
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
        let owner = u32::from(*single.get(&OWNER)?);
        let shown = u32::from(acl.mask.unwrap_or(acl.group));
        let others = u32::from(*single.get(&OTHERS)?);
        let sound = rest.is_empty() && (acl.mask.is_some() || !named);
        sound.then_some((owner << 6 | shown << 3 | others, acl))
    }

    /// The attribute for a file with this mode, in the order that the kernel requires.
    pub fn encode(&self, mode: u32) -> Vec<u8> {
        let mut bytes = VERSION.to_vec();
        let mut entry = |tag, permissions, id: u32| {
            bytes.extend([tag, 0, permissions, 0]);
            bytes.extend(id.to_le_bytes());
        };
        entry(OWNER, bits(mode, 6), u32::MAX);
        for (id, permissions) in &self.users {
            entry(USER, *permissions, *id);
        }
        entry(OWNING_GROUP, self.group, u32::MAX);
        for (id, permissions) in &self.groups {
            entry(GROUP, *permissions, *id);
        }
        if let Some(mask) = self.mask {
            entry(MASK, mask, u32::MAX);
        }
        entry(OTHERS, bits(mode, 0), u32::MAX);
        bytes
    }

    /// What an entry is worth under the mask.
    pub fn effective(&self, permissions: u8) -> u8 {
        permissions & self.mask.unwrap_or(7)
    }
}

/// Permissions as `ls` and `setfacl` write them.
pub fn letters(permissions: u8) -> String {
    [(READ, 'r'), (WRITE, 'w'), (ENTER, 'x')]
        .map(|(bit, letter)| if permissions & bit == 0 { '-' } else { letter })
        .iter()
        .collect()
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    pub owner: Owner,
    pub acl: Option<Acl>,
    /// What new files and directories get, with the mode of that ACL.
    pub inherited: Option<(u32, Acl)>,
}

impl Permissions {
    /// Without an ACL.
    pub fn plain(owner: Owner) -> Self {
        Self {
            owner,
            acl: None,
            inherited: None,
        }
    }

    /// Give the accounts and groups what they name, also in everything created later.
    /// The group bits of the mode are for the owning group.
    pub fn granting(owner: Owner, users: BTreeMap<u32, u8>, groups: BTreeMap<u32, u8>) -> Self {
        if users.is_empty() && groups.is_empty() {
            return Self::plain(owner);
        }
        let group = bits(owner.mode, 3);
        let named = users.values().chain(groups.values());
        // A narrower mask would take away what an entry says. With an empty one Linux skips the
        // ACL, and an account without access would get what everyone else gets.
        let mask = match named.fold(group, |all, one| all | one) {
            0 => READ,
            mask => mask,
        };
        let mode = owner.mode & !0o070 | u32::from(mask) << 3;
        let acl = Acl {
            group,
            mask: Some(mask),
            users,
            groups,
        };
        Self {
            owner: Owner { mode, ..owner },
            inherited: Some((mode & 0o777, acl.clone())),
            acl: Some(acl),
        }
    }

    /// The same access to something inside the directory, for its owner `uid`. A file can be
    /// run only if it is `executable` already.
    pub fn below(&self, uid: u32, directory: bool, executable: bool) -> Self {
        let mode = self.owner.mode | 0o700;
        if directory {
            let owner = Owner {
                uid,
                mode,
                ..self.owner
            };
            return Self {
                owner,
                ..self.clone()
            };
        }
        let allowed = if executable { 7 } else { 6 };
        let acl = self.acl.clone().map(|acl| Acl {
            mask: Some(acl.effective(allowed)),
            ..acl
        });
        Self {
            owner: Owner {
                uid,
                mode: mode & (u32::from(allowed) * 0o111),
                ..self.owner
            },
            acl,
            inherited: None,
        }
    }

    /// The owning group's own part of the mode, which a mask hides.
    pub fn group(&self) -> u8 {
        let shown = bits(self.owner.mode, 3);
        self.acl.as_ref().map_or(shown, |acl| acl.group)
    }

    /// Whether [`Self::granting`] makes exactly this out of valid numbers.
    pub fn grantable(&self) -> bool {
        let Owner { uid, gid, mode } = self.owner;
        let (users, groups) = match &self.acl {
            Some(acl) => (acl.users.clone(), acl.groups.clone()),
            None => Default::default(),
        };
        let named = || users.iter().chain(&groups);
        // The kernel reads the highest number as "nobody".
        let valid = [uid, gid].iter().all(|id| *id != u32::MAX)
            && named().all(|(id, permissions)| *id != u32::MAX && *permissions <= 7)
            && self.group() <= 7;
        let own = mode & !0o070 | u32::from(self.group()) << 3;
        let owner = Owner {
            uid,
            gid,
            mode: own,
        };
        valid && Self::granting(owner, users, groups) == *self
    }

    /// Whether the kernel lets `asker` do everything in `want`. The first class that fits
    /// decides, and of several groups one has to allow it all.
    pub fn permit(&self, asker: Asker<'_>, want: u8) -> bool {
        let Owner { uid, gid, mode } = self.owner;
        let enough = |permissions: u8| permissions & want == want;
        let plain = Acl {
            group: bits(mode, 3),
            ..Acl::default()
        };
        // Linux skips an ACL with an empty mask.
        let counts = |_: &&Acl| bits(mode, 3) != 0;
        let acl = self.acl.as_ref().filter(counts).unwrap_or(&plain);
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
    fn an_acl_is_read_as_the_kernel_writes_it() {
        let acl = Acl {
            group: 5,
            mask: Some(5),
            users: [(1001, 7)].into(),
            groups: [(1002, 5)].into(),
        };
        assert_eq!(Acl::decode(&raw(&ENTRIES)), Some((0o750, acl.clone())));
        assert_eq!(acl.encode(0o2750), raw(&ENTRIES));
        let simple = raw(&[
            (OWNER, 6, NOBODY),
            (OWNING_GROUP, 4, NOBODY),
            (OTHERS, 0, NOBODY),
        ]);
        let (mode, acl) = Acl::decode(&simple).unwrap();
        assert_eq!((mode, acl.mask), (0o640, None));
        assert_eq!(acl.encode(mode), simple);

        let without = |tag| ENTRIES.into_iter().filter(move |entry| entry.0 != tag);
        for tag in [OWNER, OWNING_GROUP, MASK, OTHERS] {
            let missing: Vec<_> = without(tag).collect();
            assert_eq!(Acl::decode(&raw(&missing)), None, "{tag}");
        }
        // One named entry of either kind already needs a mask.
        for tag in [USER, GROUP] {
            let missing: Vec<_> = without(tag).filter(|entry| entry.0 != MASK).collect();
            assert_eq!(Acl::decode(&raw(&missing)), None, "{tag}");
        }
        for more in [
            (USER, 7, 1001),
            (GROUP, 1, 1002),
            (MASK, 5, 0),
            (0x40, 0, 0),
            (USER, 8, 1),
        ] {
            let entries: Vec<_> = ENTRIES.into_iter().chain([more]).collect();
            assert_eq!(Acl::decode(&raw(&entries)), None, "{more:?}");
        }
        let whole = raw(&ENTRIES);
        assert_eq!(Acl::decode(&whole[..whole.len() - 1]), None);
        let other = [&[1, 0, 0, 0], &whole[4..]].concat();
        assert_eq!(Acl::decode(&other), None);
        assert_eq!(Acl::decode(b""), None);
    }

    #[test]
    fn named_access_keeps_the_group_and_is_passed_on() {
        let owner = Owner {
            uid: 1000,
            gid: 100,
            mode: 0o2750,
        };
        let plain = Permissions::plain(owner);
        assert_eq!((plain.owner, &plain.acl), (owner, &None));
        assert_eq!((plain.inherited.clone(), plain.group()), (None, 5));
        let named = Permissions::granting(owner, [(1001, 7)].into(), [(1002, 0)].into());
        // The mode shows the mask, the group keeps its own part.
        assert_eq!((named.owner.mode, named.group()), (0o2770, 5));
        assert_eq!(named.inherited, Some((0o770, named.acl.clone().unwrap())));
        let may = |uid, groups: &[u32]| {
            let asker = Asker {
                uid: Some(uid),
                groups,
            };
            [READ, WRITE].map(|want| named.permit(asker, want))
        };
        assert_eq!(may(1001, &[]), [true; 2]);
        assert_eq!(may(1003, &[100]), [true, false]);
        assert_eq!(may(1003, &[1002]), [false; 2]);
        assert!(plain.grantable() && named.grantable());
    }

    #[test]
    fn no_access_counts_also_where_everyone_else_may_read() {
        let owner = Owner {
            uid: 0,
            gid: 100,
            mode: 0o705,
        };
        let named = Permissions::granting(owner, [(1001, 0)].into(), [].into());
        assert_eq!((named.owner.mode, named.group()), (0o745, 0));
        let may = |permissions: &Permissions, uid, groups: &[u32]| {
            let uid = Some(uid);
            permissions.permit(Asker { uid, groups }, READ)
        };
        assert!(named.grantable() && !may(&named, 1001, &[]) && !may(&named, 7, &[100]));
        assert!(may(&named, 7, &[]));
        assert!(!may(&named.below(0, false, false), 1001, &[]));
        // As setfacl writes it: only owner, group and others count.
        let mut empty = named.clone();
        empty.owner.mode = 0o705;
        empty.acl.as_mut().unwrap().mask = Some(0);
        assert!(may(&empty, 1001, &[]) && !may(&empty, 7, &[100]));
        assert!(!empty.grantable());
    }

    #[test]
    fn files_inside_get_the_same_access_but_are_not_made_executable() {
        let owner = |uid, mode| Owner {
            uid,
            gid: 100,
            mode,
        };
        let plain = Permissions::plain(owner(0, 0o2570));
        assert_eq!(plain.below(7, true, false).owner, owner(7, 0o2770));
        assert_eq!(plain.below(7, false, false).owner, owner(7, 0o660));
        assert_eq!(plain.below(7, false, true).owner, owner(7, 0o770));

        let named = Permissions::granting(owner(0, 0o750), [(1001, 7)].into(), [].into());
        assert_eq!(named.below(7, true, false).inherited, named.inherited);
        let file = named.below(7, false, false);
        assert_eq!((file.owner, &file.inherited), (owner(7, 0o660), &None));
        // As the kernel does it for a new file: only the mask is narrower.
        let acl = file.acl.unwrap();
        assert_eq!((acl.mask, acl.users[&1001]), (Some(6), 7));
        let script = named.below(7, false, true);
        assert_eq!((script.owner.mode, script.acl), (0o770, named.acl));
    }

    #[test]
    fn the_first_class_that_fits_decides() {
        let access = |mode, acl: Option<&Acl>| Permissions {
            inherited: None,
            owner: Owner {
                uid: 1000,
                gid: 100,
                mode,
            },
            acl: acl.cloned(),
        };
        let (_, acl) = Acl::decode(&raw(&ENTRIES)).unwrap();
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
