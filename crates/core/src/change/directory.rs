//! Who may use the top directory of a filesystem.

use serde::{Deserialize, Serialize};

use super::Target;
use crate::acl::{Acl, Permissions, bits, letters};
use crate::format::quote;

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
    pub before: Permissions,
    pub after: Permissions,
    /// The filesystems in which ACLs begin to count, because this one passes `acltype` on.
    pub enable: Vec<String>,
}

impl Directory {
    pub fn supported(&self) -> bool {
        self.before != self.after
            && writable(&self.after)
            && (self.enable.is_empty() || self.after.acl.is_some())
    }

    /// The commands that would do the same.
    pub fn commands(&self) -> String {
        let at = quote(&self.mountpoint);
        let Owner { uid, gid, mode } = self.after.owner;
        let mut lines = Vec::new();
        if let Some(args) = self.enabling() {
            let args: Vec<_> = args.iter().map(|arg| quote(arg)).collect();
            lines.push(format!("zfs {}", args.join(" ")));
        }
        lines.push(format!("chown {uid}:{gid} {at}"));
        match (&self.after.acl, &self.before) {
            (Some(acl), _) => {
                let own = entries(acl, mode);
                let passed: Vec<_> = own.iter().map(|entry| format!("d:{entry}")).collect();
                let all = [own, passed].concat().join(",");
                lines.push(format!("setfacl --set {all} {at}"));
            }
            (None, before) if before.acl.is_some() || before.inherited.is_some() => {
                lines.push(format!("setfacl -b {at}"));
            }
            _ => {}
        }
        lines.push(format!("chmod {mode:04o} {at}"));
        lines.join("\n")
    }

    /// Makes OpenZFS store and apply ACLs. Linux knows only this type.
    pub fn enabling(&self) -> Option<Vec<String>> {
        let args = ["set", "--", "acltype=posix", &self.dataset.name];
        (!self.enable.is_empty()).then(|| args.map(str::to_owned).into())
    }
}

/// Whether Zino gives a directory these permissions itself.
pub(super) fn writable(permissions: &Permissions) -> bool {
    permissions.owner.mode & !MODE == 0 && permissions.grantable()
}

fn entries(acl: &Acl, mode: u32) -> Vec<String> {
    let named = |kind, entries: &std::collections::BTreeMap<u32, u8>| {
        let entry = |(id, bits): (&u32, &u8)| format!("{kind}:{id}:{}", letters(*bits));
        entries.iter().map(entry).collect::<Vec<_>>()
    };
    [
        vec![format!("u::{}", letters(bits(mode, 6)))],
        named("u", &acl.users),
        vec![format!("g::{}", letters(acl.group))],
        named("g", &acl.groups),
        vec![
            format!("m::{}", letters(acl.effective(7))),
            format!("o::{}", letters(bits(mode, 0))),
        ],
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_zino_writes_itself_is_supported() {
        let owner = Owner {
            uid: 0,
            gid: 0,
            mode: 0o755,
        };
        let plain = |owner| Permissions::plain(owner);
        let to = |after| Directory {
            dataset: Target {
                name: "tank".into(),
                guid: "1".into(),
            },
            mountpoint: "/tank".into(),
            before: plain(owner),
            after,
            enable: Vec::new(),
        };
        assert!(!to(plain(owner)).supported());
        assert!(to(plain(Owner { uid: 1000, ..owner })).supported());
        let mode = |mode| to(plain(Owner { mode, ..owner })).supported();
        assert!(mode(0o3770));
        assert!(!mode(0o4755) && !mode(0o10755));
        let nobody = u32::MAX;
        assert!(
            !to(plain(Owner {
                uid: nobody,
                ..owner
            }))
            .supported()
        );
        assert!(
            !to(plain(Owner {
                gid: nobody,
                ..owner
            }))
            .supported()
        );

        let granting = |id, bits| Permissions::granting(owner, [(id, bits)].into(), [].into());
        assert!(to(granting(1000, 7)).supported());
        assert!(!to(granting(nobody, 7)).supported() && !to(granting(1000, 8)).supported());
        // Nothing is inherited, or the mask limits an entry.
        let mut other = granting(1000, 7);
        other.inherited = None;
        assert!(!to(other).supported());
        let mut other = granting(1000, 7);
        other.owner.mode = 0o755;
        other.acl.as_mut().unwrap().mask = Some(5);
        assert!(!to(other).supported());

        let enable = |after| Directory {
            enable: vec!["tank".into()],
            ..to(after)
        };
        assert!(enable(granting(1000, 7)).supported());
        assert!(!enable(plain(Owner { uid: 1000, ..owner })).supported());
        assert_eq!(to(granting(1000, 7)).enabling(), None);
        let args = enable(granting(1000, 7)).enabling().unwrap();
        assert_eq!(args, ["set", "--", "acltype=posix", "tank"]);
        assert_eq!(
            enable(granting(1000, 7)).commands(),
            "zfs set -- acltype=posix tank\nchown 0:0 /tank\nsetfacl --set u::rwx,u:1000:rwx,g::r-x,m::rwx,o::r-x,d:u::rwx,d:u:1000:rwx,d:g::r-x,d:m::rwx,d:o::r-x /tank\nchmod 0775 /tank"
        );
        let back = Directory {
            before: granting(1000, 7),
            ..to(plain(owner))
        };
        assert_eq!(
            back.commands(),
            "chown 0:0 /tank\nsetfacl -b /tank\nchmod 0755 /tank"
        );
        // Either ACL alone has to go as well.
        for (acl, inherited) in [(true, false), (false, true), (false, false)] {
            let mut before = granting(1000, 7);
            before.acl = before.acl.filter(|_| acl);
            before.inherited = before.inherited.filter(|_| inherited);
            let back = Directory {
                before,
                ..to(plain(owner))
            };
            assert_eq!(back.commands().contains("setfacl -b"), acl || inherited);
        }
    }
}
