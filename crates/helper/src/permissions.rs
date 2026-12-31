//! Who may use the top directory of a mounted filesystem (ADR 0047).

use std::ffi::CStr;
use std::fs::File;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::sync::atomic::Ordering;

use rustix::fs::{Dir, FileType, Gid, Mode, OFlags, Uid, XattrFlags};
use rustix::io::Errno;

use super::datasets::Caller;
use super::jobs::Progress;
use super::shares::{Failure, granted};
use super::{Grants, Mounted, Reason, Root, files};
use zino_core::acl::{self, Acl, Permissions};
use zino_core::change::{Directory, Owner};
use zino_core::dataset;
use zino_core::query::Query;
use zino_system::host::{self, Secret};

pub(super) async fn directory(
    root: &impl Root,
    grants: &Grants,
    plan: &Directory,
    caller: Caller<'_>,
) -> Result<(), Failure> {
    if !plan.supported() {
        return Err(Reason::BadRequest.into());
    }
    granted(root, grants, &plan.dataset).await?;
    let datasets = dataset::list(root.read(Query::DatasetList).await.capture())
        .map_err(|_| Reason::StatusFailed)?;
    let found = datasets.get(&plan.dataset.name).ok_or(Reason::Stale)?;
    if found.mounted_at() != Some(&plan.mountpoint) || found.guid.to_string() != plan.dataset.guid {
        return Err(Reason::Stale.into());
    }
    let place = Mounted {
        dataset: plan.dataset.name.clone(),
        at: plan.mountpoint.clone(),
    };
    let without_acls = async || {
        let types = root.read(Query::AclTypes(place.dataset.clone())).await;
        dataset::without_acls(types.capture(), &place.dataset)
    };
    if plan.after.acl.is_some()
        && without_acls().await.map_err(|_| Reason::StatusFailed)? != plan.enable
    {
        return Err(Reason::Stale.into());
    }
    if root.permissions(place.clone()).await? != plan.before {
        return Err(Reason::Stale.into());
    }
    let lock = caller.ready()?;
    let mut before = Before::All(plan.before.clone());
    if let Some(args) = plan.enabling() {
        if let Err(native) = root.zfs(args, Secret::Nothing, lock).await {
            return Err(Failure::from(Reason::CommandFailed).telling(native));
        }
        if without_acls().await != Ok(Vec::new()) {
            return Err(Reason::Unverified.into());
        }
        // An ACL from earlier may count again and contradict the mode. The reviewed one
        // replaces it.
        before = Before::Owner(plan.before.owner);
    }
    let enabled = matches!(before, Before::Owner(_));
    match root
        .set_permissions(place, before, plan.after.clone())
        .await
    {
        // Both would say that nothing ran, but ACLs count by now.
        Err(Reason::Stale | Reason::UnsafeFile) if enabled => Err(Reason::Unverified.into()),
        result => Ok(result?),
    }
}

/// What must still be there when a directory changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Before {
    All(Permissions),
    Owner(Owner),
}

impl Before {
    pub fn is(&self, found: &Permissions) -> bool {
        match self {
            Self::All(all) => found == all,
            Self::Owner(owner) => found.owner == *owner,
        }
    }
}

/// Who may use the top directory of a mounted dataset.
pub(super) fn read(place: &Mounted) -> Result<Permissions, Reason> {
    read_from(&files::readable(&files::mounted(place)?)?)
}

fn read_from(dir: &File) -> Result<Permissions, Reason> {
    let attribute = |name: &str, bytes: &mut [u8]| rustix::fs::fgetxattr(dir, name, bytes);
    host::permissions(dir.metadata(), attribute).map_err(|_| Reason::UnsafeFile)
}

/// Change the top directory of a mounted dataset if it is still as `before`.
pub(super) fn set(place: &Mounted, before: &Before, after: &Permissions) -> Result<(), Reason> {
    let dir = files::readable(&files::mounted(place)?)?;
    change(&dir, before, after)
}

fn change(dir: &File, before: &Before, after: &Permissions) -> Result<(), Reason> {
    let found = match before {
        Before::All(_) => read_from(dir)?,
        Before::Owner(_) => {
            let meta = dir.metadata().map_err(|_| Reason::UnsafeFile)?;
            Permissions::plain(host::owner(&meta))
        }
    };
    if !before.is(&found) {
        return Err(Reason::Stale);
    }
    apply(dir, after).map_err(|_| Reason::CommandFailed)?;
    match read_from(dir)? == *after {
        true => Ok(()),
        false => Err(Reason::Unverified),
    }
}

/// Give an open file or directory these permissions.
fn apply(file: &File, after: &Permissions) -> Result<(), Errno> {
    let write = |name, acl: &Acl, mode| {
        rustix::fs::fsetxattr(file, name, &acl.encode(mode), XattrFlags::empty())
    };
    let remove = |name| match rustix::fs::fremovexattr(file, name) {
        Err(Errno::NODATA | Errno::OPNOTSUPP) => Ok(()),
        other => other,
    };
    let Owner { uid, gid, mode } = after.owner;
    // A new owner clears special bits, so the mode comes later.
    rustix::fs::fchown(file, Some(Uid::from_raw(uid)), Some(Gid::from_raw(gid)))?;
    // Until its mask counts, a wider mode would be for the group, so the order differs.
    if let Some(acl) = &after.acl {
        write(acl::ACCESS, acl, mode)?;
    }
    rustix::fs::fchmod(file, Mode::from_raw_mode(mode))?;
    if after.acl.is_none() {
        remove(acl::ACCESS)?;
    }
    match &after.inherited {
        Some((mode, acl)) => write(acl::DEFAULT, acl, *mode),
        None => remove(acl::DEFAULT),
    }
}

/// Give everything below the top directory of a mounted dataset the access that `top` has.
pub(super) fn set_below(
    place: &Mounted,
    top: &Permissions,
    progress: &Progress,
) -> Result<(), Reason> {
    walk(files::readable(&files::mounted(place)?)?, top, progress)
}

/// Every open level needs a file descriptor, of which the helper has 1024.
const DEEPEST: usize = 256;

/// Links, other filesystems and what disappears meanwhile are left alone. An error elsewhere
/// is counted and the rest goes on, as is everything below the deepest level.
fn walk(root: File, top: &Permissions, progress: &Progress) -> Result<(), Reason> {
    let mut open = vec![Dir::new(root).map_err(|_| Reason::UnsafeFile)?];
    while let Some(dir) = open.last_mut() {
        if progress.stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let Some(entry) = dir.next() else {
            open.pop();
            continue;
        };
        let depth = open.len();
        let next = entry.and_then(|entry| {
            let name = entry.file_name();
            // OpenZFS shows its snapshots here with `snapdir=visible`.
            let snapshots = depth == 1 && name == c".zfs";
            if snapshots || name == c"." || name == c".." {
                return Ok(None);
            }
            let parent = open.last().ok_or(Errno::BADF)?.fd()?;
            below(parent, name, top, progress)
        });
        match next {
            Ok(Some(dir)) if depth < DEEPEST => open.push(dir),
            Ok(None) | Err(Errno::NOENT | Errno::XDEV) => {}
            Ok(Some(_)) | Err(_) => {
                progress.failed.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    match progress.failed.load(Ordering::Relaxed) {
        0 => Ok(()),
        _ => Err(Reason::PartlyChanged),
    }
}

/// Change one entry and return it if it is a directory.
fn below(
    parent: BorrowedFd<'_>,
    name: &CStr,
    top: &Permissions,
    progress: &Progress,
) -> Result<Option<Dir>, Errno> {
    let pinned = files::pin(parent, name)?;
    let stat = rustix::fs::fstat(&pinned)?;
    let directory = match FileType::from_raw_mode(stat.st_mode) {
        FileType::Directory => true,
        FileType::RegularFile => false,
        _ => return Ok(None),
    };
    // The name may belong to something else by now, but the descriptor does not.
    let again = format!("/proc/self/fd/{}", pinned.as_raw_fd());
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let file = File::from(rustix::fs::open(again, flags, Mode::empty())?);
    let wanted = top.below(stat.st_uid, directory, stat.st_mode & 0o111 != 0);
    // An ACL that Zino cannot read is replaced as well.
    if read_from(&file).as_ref() != Ok(&wanted) {
        apply(&file, &wanted)?;
        progress.changed.fetch_add(1, Ordering::Relaxed);
    }
    directory.then(|| Dir::new(file)).transpose()
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::os::fd::AsFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};

    use rustix::fs::CWD;

    use super::*;

    #[test]
    fn a_directory_changes_only_from_the_reviewed_state() {
        let path = std::env::temp_dir().join(format!("zino-owner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o750)).unwrap();
        // As the helper pins a mounted directory.
        let pinned = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH)
            .open(&path)
            .unwrap();
        let dir = files::readable(&pinned).unwrap();
        let meta = dir.metadata().unwrap();
        let owner = |mode| Owner {
            uid: meta.uid(),
            gid: meta.gid(),
            mode,
        };
        let plain = |mode| Permissions::plain(owner(mode));
        let (before, after) = (plain(0o750), plain(0o2770));
        let all = |permissions: &Permissions| Before::All(permissions.clone());
        assert_eq!(change(&dir, &all(&after), &before), Err(Reason::Stale));
        assert_eq!(change(&dir, &all(&before), &after), Ok(()));
        assert_eq!(dir.metadata().unwrap().mode() & 0o7777, 0o2770);

        let named = Permissions::granting(owner(0o2750), [(4711, 7)].into(), [(4712, 5)].into());
        match change(&dir, &all(&after), &named) {
            // The filesystem of the build has no ACLs.
            Err(Reason::CommandFailed) => {}
            result => {
                assert_eq!((result, read_from(&dir)), (Ok(()), Ok(named.clone())));
                std::fs::write(path.join("new"), "").unwrap();
                let new = File::open(path.join("new")).unwrap();
                let inherited = read_from(&new).unwrap().acl.unwrap();
                assert_eq!(inherited.users, [(4711, 7)].into());
                assert_eq!(change(&dir, &all(&after), &before), Err(Reason::Stale));
                // Only the owner and the mode count where an earlier ACL may be left.
                let other = Before::Owner(before.owner);
                assert_eq!(change(&dir, &other, &named), Err(Reason::Stale));
                let same = Before::Owner(named.owner);
                assert_eq!(change(&dir, &same, &named), Ok(()));
                // The group keeps its own part, without what the mask allowed.
                assert_eq!(change(&dir, &all(&named), &before), Ok(()));
                assert_eq!(read_from(&dir), Ok(before));
            }
        }
        // Not the root of a mounted dataset.
        let place = Mounted {
            dataset: "tank".into(),
            at: path.to_string_lossy().into_owned(),
        };
        assert_eq!(read(&place), Err(Reason::UnsafeFile));
        assert_eq!(set(&place, &all(&after), &after), Err(Reason::UnsafeFile));
        let below = set_below(&place, &after, &Progress::default());
        assert_eq!(below, Err(Reason::UnsafeFile));
        std::fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn a_very_deep_tree_is_changed_only_so_far() {
        let base = std::env::temp_dir().join(format!("zino-deep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let deep = |levels| base.join(vec!["d"; levels].join("/"));
        std::fs::create_dir_all(deep(DEEPEST + 1)).unwrap();
        let meta = std::fs::metadata(&base).unwrap();
        let wanted = Permissions::plain(Owner {
            uid: meta.uid(),
            gid: meta.gid(),
            mode: 0o711,
        });
        let progress = Progress::default();
        let result = walk(File::open(&base).unwrap(), &wanted, &progress);
        assert_eq!(result, Err(Reason::PartlyChanged));
        assert_eq!(progress.failed.load(Ordering::Relaxed), 1);
        let mode = |levels| std::fs::metadata(deep(levels)).unwrap().mode() & 0o777;
        assert_eq!(mode(DEEPEST), 0o711);
        assert_ne!(mode(DEEPEST + 1), 0o711);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn everything_inside_follows_the_top_directory() {
        let base = std::env::temp_dir().join(format!("zino-below-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (top, outside) = (base.join("top"), base.join("outside"));
        for dir in ["top/a/b", "top/.zfs", "top/a/.zfs", "outside"] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        let chmod = |path: &str, mode| {
            std::fs::set_permissions(base.join(path), PermissionsExt::from_mode(mode)).unwrap();
        };
        for (path, mode) in [
            ("top/a/b/file", 0o600),
            ("top/script", 0o4711),
            ("top/.zfs/file", 0o600),
            ("top/a/.zfs/file", 0o600),
            ("outside/file", 0o600),
        ] {
            std::fs::write(base.join(path), "").unwrap();
            chmod(path, mode);
        }
        chmod("top/a", 0o700);
        symlink(&outside, top.join("link")).unwrap();
        symlink(outside.join("file"), top.join("a/link")).unwrap();
        rustix::fs::mknodat(CWD, top.join("fifo"), FileType::Fifo, Mode::RUSR, 0).unwrap();

        let meta = std::fs::metadata(&top).unwrap();
        let wanted = Permissions::plain(Owner {
            uid: meta.uid(),
            gid: meta.gid(),
            mode: 0o2750,
        });
        let run = |progress: &Progress| walk(File::open(&top).unwrap(), &wanted, progress);
        let mode = |path: &str| {
            let meta = std::fs::symlink_metadata(base.join(path)).unwrap();
            meta.mode() & 0o7777
        };
        let stopped = Progress::default();
        stopped.stop.store(true, Ordering::Relaxed);
        assert_eq!((run(&stopped), mode("top/a")), (Ok(()), 0o700));

        let progress = Progress::default();
        assert_eq!(run(&progress), Ok(()));
        for (path, expected) in [
            ("top/a", 0o2750),
            ("top/a/b", 0o2750),
            ("top/a/b/file", 0o640),
            ("top/script", 0o750),
            // Only at the top is this the directory of OpenZFS.
            ("top/a/.zfs/file", 0o640),
            ("top/.zfs/file", 0o600),
            ("top/fifo", 0o400),
            ("outside/file", 0o600),
        ] {
            assert_eq!(mode(path), expected, "{path}");
        }
        assert_eq!(progress.changed.load(Ordering::Relaxed), 6);
        let again = Progress::default();
        assert_eq!(run(&again), Ok(()));
        assert_eq!(again.changed.load(Ordering::Relaxed), 0);

        // The walk goes on past a name that is gone by now.
        let dir = File::open(&top).unwrap();
        let gone = below(dir.as_fd(), c"gone", &wanted, &again);
        assert_eq!(gone.err(), Some(Errno::NOENT));
        // No program that the helper starts meanwhile inherits a directory.
        let inner = below(dir.as_fd(), c"a", &wanted, &again).unwrap().unwrap();
        let flags = rustix::io::fcntl_getfd(inner.fd().unwrap()).unwrap();
        assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));

        // Only root can give a file to a group of others.
        if !rustix::process::geteuid().is_root() {
            let other = Permissions::plain(Owner {
                gid: 0,
                ..wanted.owner
            });
            let progress = Progress::default();
            let result = walk(File::open(&top).unwrap(), &other, &progress);
            assert_eq!(result, Err(Reason::PartlyChanged));
            // What is in a directory that kept its permissions is not reached.
            assert_eq!(progress.failed.load(Ordering::Relaxed), 2);
            assert_eq!(progress.changed.load(Ordering::Relaxed), 0);
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
