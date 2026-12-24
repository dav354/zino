//! Who may use the top directory of a mounted filesystem (ADR 0047).

use std::fs::File;

use rustix::fs::{Gid, Mode, Uid, XattrFlags};
use rustix::io::Errno;

use super::datasets::Caller;
use super::shares::granted;
use super::{Grants, Mounted, Reason, Root, files};
use zino_core::acl::{self, Acl, Permissions};
use zino_core::change::{Directory, Owner};
use zino_core::dataset::{self, DatasetKind};
use zino_core::query::Query;
use zino_system::host;

pub(super) async fn directory(
    root: &impl Root,
    grants: &Grants,
    plan: &Directory,
    caller: Caller<'_>,
) -> Result<(), Reason> {
    if !plan.supported() {
        return Err(Reason::BadRequest);
    }
    granted(root, grants, &plan.dataset).await?;
    let datasets = dataset::list(root.read(Query::DatasetList).await.capture())
        .map_err(|_| Reason::StatusFailed)?;
    let found = datasets.get(&plan.dataset.name).ok_or(Reason::Stale)?;
    let mounted = matches!(&found.kind, DatasetKind::Filesystem { mounted: true, mountpoint }
        if mountpoint.value == plan.mountpoint);
    if !mounted || found.guid.to_string() != plan.dataset.guid {
        return Err(Reason::Stale);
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
        return Err(Reason::Stale);
    }
    if root.permissions(place.clone()).await? != plan.before {
        return Err(Reason::Stale);
    }
    let lock = caller.writing.ok_or(Reason::LockFailed)?;
    if !(caller.connected)() {
        return Err(Reason::NotAllowed);
    }
    let mut before = plan.before.clone();
    if let Some(args) = plan.enabling() {
        if !root.zfs(args, None, lock).await {
            return Err(Reason::CommandFailed);
        }
        if without_acls().await != Ok(Vec::new()) {
            return Err(Reason::Unverified);
        }
        // An ACL from earlier may count again. The reviewed one replaces it.
        before = Permissions {
            owner: before.owner,
            ..root.permissions(place.clone()).await?
        };
    }
    root.set_permissions(place, before, plan.after.clone())
        .await
}

/// Who may use the top directory of a mounted dataset.
pub(super) fn read(place: &Mounted) -> Result<Permissions, Reason> {
    read_from(&files::readable(&files::mounted(place)?)?)
}

fn read_from(dir: &File) -> Result<Permissions, Reason> {
    let attribute = |name: &str, bytes: &mut [u8]| rustix::fs::fgetxattr(dir, name, bytes);
    host::permissions(dir.metadata(), attribute).map_err(|_| Reason::UnsafeFile)
}

/// Change the top directory of a mounted dataset if it still has the permissions `before`.
pub(super) fn set(
    place: &Mounted,
    before: &Permissions,
    after: &Permissions,
) -> Result<(), Reason> {
    let dir = files::readable(&files::mounted(place)?)?;
    change(&dir, before, after)
}

fn change(dir: &File, before: &Permissions, after: &Permissions) -> Result<(), Reason> {
    if read_from(dir)? != *before {
        return Err(Reason::Stale);
    }
    let write = |name, acl: &Acl, mode| {
        rustix::fs::fsetxattr(dir, name, &acl.encode(mode), XattrFlags::empty())
    };
    let remove = |name| match rustix::fs::fremovexattr(dir, name) {
        Err(Errno::NODATA | Errno::OPNOTSUPP) => Ok(()),
        other => other,
    };
    let Owner { uid, gid, mode } = after.owner;
    let apply = || {
        // A new owner clears special bits, so the mode comes later.
        rustix::fs::fchown(dir, Some(Uid::from_raw(uid)), Some(Gid::from_raw(gid)))?;
        // Until its mask counts, a wider mode would be for the group, so the order differs.
        if let Some(acl) = &after.acl {
            write(acl::ACCESS, acl, mode)?;
        }
        rustix::fs::fchmod(dir, Mode::from_raw_mode(mode))?;
        if after.acl.is_none() {
            remove(acl::ACCESS)?;
        }
        match &after.inherited {
            Some((mode, acl)) => write(acl::DEFAULT, acl, *mode),
            None => remove(acl::DEFAULT),
        }
    };
    apply().map_err(|_: Errno| Reason::CommandFailed)?;
    match read_from(dir)? == *after {
        true => Ok(()),
        false => Err(Reason::Unverified),
    }
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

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
        assert_eq!(change(&dir, &after, &before), Err(Reason::Stale));
        assert_eq!(change(&dir, &before, &after), Ok(()));
        assert_eq!(dir.metadata().unwrap().mode() & 0o7777, 0o2770);

        let named = Permissions::granting(owner(0o2750), [(4711, 7)].into(), [(4712, 5)].into());
        match change(&dir, &after, &named) {
            // The filesystem of the build has no ACLs.
            Err(Reason::CommandFailed) => {}
            result => {
                assert_eq!((result, read_from(&dir)), (Ok(()), Ok(named.clone())));
                std::fs::write(path.join("new"), "").unwrap();
                let new = File::open(path.join("new")).unwrap();
                let new = read_from(&new);
                assert_eq!(new, Err(Reason::UnsafeFile), "only directories");
                assert_eq!(change(&dir, &after, &before), Err(Reason::Stale));
                // The group keeps its own part, without what the mask allowed.
                assert_eq!(change(&dir, &named, &before), Ok(()));
                assert_eq!(read_from(&dir), Ok(before));
            }
        }
        // Not the root of a mounted dataset.
        let place = Mounted {
            dataset: "tank".into(),
            at: path.to_string_lossy().into_owned(),
        };
        assert_eq!(read(&place), Err(Reason::UnsafeFile));
        assert_eq!(set(&place, &after, &after), Err(Reason::UnsafeFile));
        std::fs::remove_dir_all(&path).unwrap();
    }
}
