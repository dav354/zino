//! Linux accounts through the name service of the host, whatever its source.
//!
//! See ADR 0049 for who may sign in.

use std::ffi::{CStr, CString, OsStr, c_char, c_int};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr;

use zino_core::accounts::Role;

use crate::host::{effective_uid, ids};

/// Members may do everything the helper was granted, like root.
const ADMINISTRATORS: &CStr = c"sudo";
/// Members may only look.
const VIEWERS: &CStr = c"zino-viewer";
/// No answer of a sane host is longer.
const LONGEST: usize = 1 << 20;

/// An account by number and name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub uid: u32,
    pub name: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AccountError {
    /// ADR 0004 keeps the web process unprivileged.
    Root,
    Unresolved,
}

/// What the name service says about an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub account: Account,
    pub group: u32,
    pub home: PathBuf,
    shell: String,
}

/// Check process privileges without consulting NSS or PAM.
pub fn unprivileged_uid() -> Result<u32, AccountError> {
    let (uid, _) = ids();
    if uid == 0 || effective_uid() == 0 {
        return Err(AccountError::Root);
    }
    Ok(uid)
}

/// Resolve the real UID through NSS, ignoring `$USER` and `$LOGNAME`.
pub fn invoking_entry() -> Result<Entry, AccountError> {
    entry(unprivileged_uid()?)
}

/// Whether the process runs with root's real and effective UID, as under `sudo`.
pub fn running_as_root() -> bool {
    ids().0 == 0 && effective_uid() == 0
}

/// Look up a non-root account by UID.
pub fn entry(uid: u32) -> Result<Entry, AccountError> {
    if uid == 0 {
        return Err(AccountError::Root);
    }
    // SAFETY: `lookup` passes pointers to live storage of the stated size.
    let found =
        lookup(|entry, buf, len, found| unsafe { libc::getpwuid_r(uid, entry, buf, len, found) });
    found
        .filter(|entry| entry.account.uid == uid)
        .ok_or(AccountError::Unresolved)
}

/// Look up any account by name.
pub fn named(name: &str) -> Option<Entry> {
    let name = CString::new(name).ok()?;
    // SAFETY: `name` is NUL-terminated, the rest as in `entry`.
    lookup(|entry, buf, len, found| unsafe {
        libc::getpwnam_r(name.as_ptr(), entry, buf, len, found)
    })
}

impl Entry {
    /// Nobody signs in as an account without a login shell, so it can only run a service.
    pub fn is_service(&self) -> bool {
        let program = self.shell.rsplit('/').next();
        matches!(program, Some("nologin" | "false"))
    }

    /// What the groups of the account allow at this moment.
    pub fn role(&self) -> Option<Role> {
        if self.account.uid == 0 {
            return Some(Role::Administrator);
        }
        let groups = self.groups()?;
        let member = |name| group(name).is_some_and(|gid| groups.contains(&gid));
        self.role_of_member(member(ADMINISTRATORS), member(VIEWERS))
    }

    /// Without a login shell, `sudo` is of no use on the host, so it is none here either.
    fn role_of_member(&self, administrator: bool, viewer: bool) -> Option<Role> {
        if administrator && !self.is_service() {
            Some(Role::Administrator)
        } else {
            viewer.then_some(Role::Viewer)
        }
    }

    /// Every group of the account, also those of a directory service.
    pub fn groups(&self) -> Option<Vec<u32>> {
        let name = CString::new(self.account.name.as_str()).ok()?;
        let mut groups = vec![0; 64];
        loop {
            let room = c_int::try_from(groups.len()).ok()?;
            let mut count = room;
            // SAFETY: `name` is NUL-terminated and `groups` has room for `count` numbers.
            let rc = unsafe {
                libc::getgrouplist(name.as_ptr(), self.group, groups.as_mut_ptr(), &mut count)
            };
            let needed = usize::try_from(count).ok()?;
            if rc >= 0 {
                groups.truncate(needed);
                return Some(groups);
            }
            // glibc says how many there are; never loop on the same size.
            let more = needed.max(2 * groups.len());
            if more > LONGEST {
                return None;
            }
            groups.resize(more, 0);
        }
    }
}

type Found<T> = *mut *mut T;

/// Call a reentrant function of the name service with a buffer that is long enough, and take
/// what `read` copies out of its answer.
fn reentrant<T, U>(
    call: impl Fn(*mut T, *mut c_char, usize, Found<T>) -> c_int,
    read: impl Fn(&T) -> Option<U>,
) -> Option<U> {
    let mut len = 1024;
    loop {
        let mut buf = vec![0 as c_char; len];
        let mut entry = MaybeUninit::<T>::uninit();
        let mut found = ptr::null_mut();
        let rc = call(entry.as_mut_ptr(), buf.as_mut_ptr(), len, &mut found);
        if rc == libc::ERANGE && len < LONGEST {
            len *= 2;
            continue;
        }
        if rc != 0 || found.is_null() {
            return None;
        }
        // SAFETY: on success `found` points to `entry`, whose strings live in `buf`.
        return read(unsafe { &*found });
    }
}

fn lookup(
    call: impl Fn(*mut libc::passwd, *mut c_char, usize, Found<libc::passwd>) -> c_int,
) -> Option<Entry> {
    reentrant(call, |entry| {
        // SAFETY: all are NUL-terminated strings in the buffer, which is still alive here.
        let (name, home, shell) = unsafe {
            (
                CStr::from_ptr(entry.pw_name),
                CStr::from_ptr(entry.pw_dir),
                CStr::from_ptr(entry.pw_shell),
            )
        };
        let name = name.to_str().ok().filter(|name| !name.is_empty())?;
        Some(Entry {
            account: Account {
                uid: entry.pw_uid,
                name: name.to_owned(),
            },
            group: entry.pw_gid,
            home: PathBuf::from(OsStr::from_bytes(home.to_bytes())),
            shell: shell.to_string_lossy().into_owned(),
        })
    })
}

fn group(name: &CStr) -> Option<u32> {
    // SAFETY: `name` is NUL-terminated, the rest points to live storage of the stated size.
    let call =
        |entry, buf, len, found| unsafe { libc::getgrnam_r(name.as_ptr(), entry, buf, len, found) };
    reentrant(call, |entry: &libc::group| Some(entry.gr_gid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_invoking_account_matches_the_real_uid() {
        match (ids().0, invoking_entry()) {
            (0, result) => assert_eq!(result, Err(AccountError::Root)),
            (uid, result) => assert_eq!(result.unwrap().account.uid, uid),
        }
    }

    #[test]
    fn root_administers_by_number_and_an_unknown_name_is_nobody() {
        let root = named("root").unwrap();
        assert_eq!(
            (root.account.uid, root.role()),
            (0, Some(Role::Administrator))
        );
        assert_eq!(entry(0), Err(AccountError::Root));
        for name in ["", "no such account", "root\0x"] {
            assert_eq!(named(name), None, "{name:?}");
        }
    }

    fn with_shell(shell: &str) -> Entry {
        Entry {
            account: Account {
                uid: 7,
                name: "zino".into(),
            },
            group: 7,
            home: PathBuf::new(),
            shell: shell.into(),
        }
    }

    #[test]
    fn an_account_without_a_login_shell_never_administers() {
        let (administrator, viewer) = (Some(Role::Administrator), Some(Role::Viewer));
        for (shell, sudo, viewers, role) in [
            ("/bin/bash", true, false, administrator),
            ("/bin/bash", true, true, administrator),
            ("/bin/bash", false, true, viewer),
            ("/bin/bash", false, false, None),
            ("/usr/sbin/nologin", true, false, None),
            ("/bin/false", true, true, viewer),
            ("/usr/sbin/nologin", false, true, viewer),
        ] {
            let found = with_shell(shell).role_of_member(sudo, viewers);
            assert_eq!(found, role, "{shell} {sudo} {viewers}");
        }
    }

    #[test]
    fn an_account_without_a_login_shell_runs_a_service() {
        for (shell, service) in [
            ("/usr/sbin/nologin", true),
            ("/run/current-system/sw/bin/nologin", true),
            ("/bin/false", true),
            ("/bin/bash", false),
            // An empty shell means /bin/sh.
            ("", false),
        ] {
            assert_eq!(with_shell(shell).is_service(), service, "{shell:?}");
        }
    }

    #[test]
    fn the_groups_include_the_primary_one() {
        let root = named("root").unwrap();
        assert!(root.groups().unwrap().contains(&root.group));
        assert_eq!(group(c"no such group"), None);
    }
}
