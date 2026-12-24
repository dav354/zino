//! Zino's exports and the top directory of a shared filesystem, version 4 of the protocol
//! (ADR 0033).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use rustix::fs::{Gid, Mode, Uid};
use rustix::io::Errno;

use super::datasets::Caller;
use super::grants::{covering, recheck};
use super::{
    Grants, Mounted, Payload, Reason, Response, Root, ShareOp, ShareRequest, WithPassphrase, files,
};
use zino_core::accounts::Names;
use zino_core::change::{Directory, Owner, Target};
use zino_core::dataset::{self, DatasetKind};
use zino_core::query::{self, Query};
use zino_core::share::{
    self, AccountPlan, AccountRefused, Connection, ExportPlan, OWN_EXPORTS, Reading, Refused,
    SmbAccounts, SmbPlan, key, own_shares, password_fits, write_exports, write_shares,
};
use zino_core::zpool::ReadError;
use zino_system::host;

pub(super) async fn shares(
    root: &impl Root,
    read_only: bool,
    grants: &Grants,
    request: ShareRequest,
    caller: Caller<'_>,
) -> Response {
    let accounts = matches!(request.op, ShareOp::Accounts | ShareOp::Account(_));
    let granted = match request.op {
        // The pages warn about shares for accounts without a password.
        ShareOp::Accounts => grants.shares() || grants.smb_users(),
        ShareOp::Account(_) => grants.smb_users(),
        _ => grants.shares(),
    };
    match (granted, accounts) {
        (true, _) => {}
        (false, true) => return Response::refused(Reason::AccountsNotGranted),
        (false, false) => return Response::refused(Reason::SharesNotGranted),
    }
    if let ShareOp::Scope = request.op {
        return super::datasets::scope(root, grants).await;
    }
    if let ShareOp::Connections = request.op {
        return match connections(root).await {
            Ok(used) => Response::done(Payload::Connections(used)),
            Err(reason) => Response::refused(reason),
        };
    }
    if let ShareOp::Accounts = request.op {
        return match accounts_now(root).await {
            Ok((users, entries, minimum)) => {
                let people = entries.into_iter();
                Response::done(Payload::Accounts(SmbAccounts {
                    entries: people
                        .filter(|(name, _)| users.person(name).is_some())
                        .collect(),
                    minimum,
                    changes: grants.smb_users() && !read_only,
                }))
            }
            Err(reason) => Response::refused(reason),
        };
    }
    if read_only {
        return Response::refused(Reason::ReadOnly);
    }
    match request.op {
        ShareOp::Scope | ShareOp::Connections | ShareOp::Accounts => {
            Response::refused(Reason::BadRequest)
        }
        ShareOp::Account(request) => match account(root, &request, caller).await {
            Ok(()) => Response::done(Payload::None),
            Err(reason) => Response::refused(reason),
        },
        ShareOp::Exports(plan) => match exports(root, grants, &plan, caller).await {
            Ok(()) => Response::done(Payload::None),
            Err((reason, refused)) => Response::answer(Some(reason), Payload::Refused(refused)),
        },
        ShareOp::Samba(plan) => match samba(root, grants, &plan, caller).await {
            Ok(()) => Response::done(Payload::None),
            Err((reason, refused)) => Response::answer(Some(reason), Payload::Refused(refused)),
        },
        ShareOp::Directory(plan) => match directory(root, grants, &plan, caller).await {
            Ok(()) => Response::done(Payload::None),
            Err(reason) => Response::refused(reason),
        },
    }
}

/// The grant that holds `dataset` is still the one from the start of this helper.
async fn granted(root: &impl Root, grants: &Grants, dataset: &Target) -> Result<(), Reason> {
    let grant = covering(grants.datasets(), &dataset.name).ok_or(Reason::NotGranted)?;
    recheck(root, grant).await
}

type Failure = (Reason, Vec<String>);

async fn exports(
    root: &impl Root,
    grants: &Grants,
    plan: &ExportPlan,
    caller: Caller<'_>,
) -> Result<(), Failure> {
    let plain = |reason| (reason, Vec::new());
    let files = root.share_files().await;
    let datasets = dataset::list(root.read(Query::DatasetList).await.capture())
        .map_err(|_| plain(Reason::StatusFailed))?;
    let native = dataset::sharing(root.read(Query::Sharing).await.capture())
        .map_err(|_| plain(Reason::StatusFailed))?;
    let reading = Reading {
        files: &files,
        datasets: &datasets,
        native: &native,
    };
    match ExportPlan::inspect(&reading, &plan.changes()) {
        Ok(current) if current == *plan => {}
        Err(Refused::Read(_)) => return Err(plain(Reason::StatusFailed)),
        _ => return Err(plain(Reason::Stale)),
    }
    for dataset in plan.datasets.values() {
        granted(root, grants, dataset).await.map_err(plain)?;
    }
    let lock = caller.writing.ok_or(plain(Reason::LockFailed))?;
    if !(caller.connected)() {
        return Err(plain(Reason::NotAllowed));
    }
    let wanted = write_exports(&plan.after);
    let refused = if root.replace_exports(Some(wanted)).await {
        // Its status says little: it fails because of the entries of others and reports success
        // after skipping an unknown host. Only the server's own table counts.
        root.load_exports(lock).await;
        let refused = plan.refused(&root.share_files().await);
        refused.unwrap_or_else(|_| vec!["all, because the active exports are unreadable".into()])
    } else {
        vec!["all, because the file could not be written".into()]
    };
    if refused.is_empty() {
        return Ok(());
    }
    let saved = files.exports.as_deref().unwrap_or_default();
    let former = saved.iter().find(|(path, _)| path == OWN_EXPORTS);
    root.replace_exports(former.map(|(_, text)| text.clone()))
        .await;
    root.load_exports(lock).await;
    // The reading decides, not the two results.
    let reason = match plan.restored(&files, &root.share_files().await) {
        true => Reason::ExportRefused,
        false => Reason::SharesNotRestored,
    };
    Err((reason, refused))
}

/// Clients of Zino's own shares. The others are nobody's business here.
async fn connections(root: &impl Root) -> Result<BTreeSet<Connection>, Reason> {
    let files = root.share_files().await;
    let own = files.own_shares.ok().and_then(|text| own_shares(&text));
    let own = own.ok_or(Reason::StatusFailed)?;
    let used = share::connections(root.read(Query::Connections).await.capture())
        .map_err(|_| Reason::StatusFailed)?;
    let ours = |used: &Connection| own.iter().any(|s| key(&s.name) == key(&used.share));
    Ok(used.into_iter().filter(ours).collect())
}

async fn samba(
    root: &impl Root,
    grants: &Grants,
    plan: &SmbPlan,
    caller: Caller<'_>,
) -> Result<(), Failure> {
    let plain = |reason| (reason, Vec::new());
    let files = root.share_files().await;
    let datasets = dataset::list(root.read(Query::DatasetList).await.capture())
        .map_err(|_| plain(Reason::StatusFailed))?;
    let native = dataset::sharing(root.read(Query::Sharing).await.capture())
        .map_err(|_| plain(Reason::StatusFailed))?;
    let reading = Reading {
        files: &files,
        datasets: &datasets,
        native: &native,
    };
    let configuration = async || share::effective(root.read(Query::Samba).await.capture());
    let former = configuration().await;
    match SmbPlan::inspect(&reading, former.as_deref().map_err(|e| *e), &plan.changes()) {
        Ok(current) if current == *plan => {}
        Err(Refused::Read(_)) => return Err(plain(Reason::StatusFailed)),
        _ => return Err(plain(Reason::Stale)),
    }
    let former = former.unwrap_or_default();
    for dataset in plan.datasets.values() {
        granted(root, grants, dataset).await.map_err(plain)?;
    }
    let lock = caller.writing.ok_or(plain(Reason::LockFailed))?;
    // A wrong value would keep `smbd` from its next start, so nothing is replaced before.
    let wanted = write_shares(&plan.after);
    let refused = match root.try_shares(wanted.clone()).await {
        Ok(tried) => plan.refused(&former, &tried),
        Err(_) => vec!["all, because Samba's check failed".into()],
    };
    if !refused.is_empty() {
        return Err((Reason::SharesRefused, refused));
    }
    if !(caller.connected)() {
        return Err(plain(Reason::NotAllowed));
    }
    let load = async || {
        let closing = plan.closing().into_iter().map(str::to_owned).collect();
        !files.smbd_runs || root.load_shares(closing, lock).await
    };
    let refused = if !root.replace_shares(Some(wanted)).await {
        vec!["all, because the file could not be written".into()]
    } else if !load().await {
        vec!["all, because the server did not load them".into()]
    } else {
        match configuration().await {
            Ok(now) => plan.refused(&former, &now),
            Err(_) => vec!["all, because Samba's configuration is unreadable".into()],
        }
    };
    if refused.is_empty() {
        return Ok(());
    }
    let saved = files.own_shares.unwrap_or_default();
    root.replace_shares((!saved.is_empty()).then_some(saved))
        .await;
    let restored = load().await && configuration().await.is_ok_and(|now| now == former);
    let reason = match restored {
        true => Reason::SharesRefused,
        false => Reason::SharesNotRestored,
    };
    Err((reason, refused))
}

/// The accounts of the host, those that Samba knows and the shortest password it wants.
async fn accounts_now(root: &impl Root) -> Result<(Names, BTreeMap<String, bool>, usize), Reason> {
    let failed = |_| Reason::StatusFailed;
    let configuration = root.read(Query::Samba).await;
    if !share::own_database(&share::effective(configuration.capture()).map_err(failed)?) {
        return Err(Reason::Unsupported);
    }
    Ok((
        Names::parse(root.read(Query::Users).await.capture()).map_err(failed)?,
        share::entries(root.read(Query::SmbAccounts).await.capture()).map_err(failed)?,
        share::minimum(root.read(Query::SmbMinimum).await.capture()).map_err(failed)?,
    ))
}

async fn account(
    root: &impl Root,
    request: &WithPassphrase<AccountPlan>,
    caller: Caller<'_>,
) -> Result<(), Reason> {
    let plan = &request.plan;
    if !request.passphrase_fits(plan.needs_password()) {
        return Err(Reason::BadRequest);
    }
    let (users, entries, minimum) = accounts_now(root).await?;
    match AccountPlan::inspect(&users, &entries, &plan.name, plan.action) {
        Ok(current) if current == *plan => {}
        Err(AccountRefused::NoPerson) => return Err(Reason::NoPerson),
        _ => return Err(Reason::Stale),
    }
    let password = request.passphrase.as_ref();
    if password.is_some_and(|password| !password_fits(password, minimum)) {
        return Err(Reason::PasswordRefused);
    }
    let lock = caller.writing.ok_or(Reason::LockFailed)?;
    if !(caller.connected)() {
        return Err(Reason::NotAllowed);
    }
    if !root.smbpasswd(plan.args(), password, lock).await {
        return Err(Reason::CommandFailed);
    }
    let now = share::entries(root.read(Query::SmbAccounts).await.capture());
    match now.is_ok_and(|now| now.get(&plan.name).copied() == plan.after()) {
        true => Ok(()),
        false => Err(Reason::Unverified),
    }
}

async fn directory(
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
    if caller.writing.is_none() {
        return Err(Reason::LockFailed);
    }
    if !(caller.connected)() {
        return Err(Reason::NotAllowed);
    }
    let place = Mounted {
        dataset: plan.dataset.name.clone(),
        at: plan.mountpoint.clone(),
    };
    root.set_owner(place, plan.before, plan.after).await
}

/// Replace a file in one step, or remove it. Its directory may be missing.
pub(super) fn replace(path: &Path, text: Option<&str>) -> io::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    match DirBuilder::new().mode(0o755).create(dir) {
        Ok(()) => fs::set_permissions(dir, Permissions::from_mode(0o755))?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let absent = |removed: io::Result<()>| match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    };
    match text {
        None => absent(fs::remove_file(path))?,
        Some(text) => {
            // The server skips hidden names.
            let mut new = std::ffi::OsString::from(".");
            new.push(name);
            new.push(".new");
            let new = dir.join(new);
            absent(fs::remove_file(&new))?;
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o644)
                .open(&new)?;
            file.set_permissions(Permissions::from_mode(0o644))?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            fs::rename(&new, path)?;
        }
    }
    File::open(dir)?.sync_all()
}

/// Let `testparm` read a private copy of the configuration that includes `text`.
pub(super) async fn try_shares(base: &Path, text: String) -> Result<String, ReadError> {
    let dir = base.join("samba");
    let prepare = {
        let dir = dir.clone();
        move || {
            let main = fs::read_to_string(share::SAMBA)?;
            let own = dir.join("zino.conf");
            let main =
                share::with_own(&main, &own.to_string_lossy()).ok_or(io::ErrorKind::InvalidData)?;
            // Left behind by a helper that was killed.
            let _ = fs::remove_dir_all(&dir);
            DirBuilder::new().mode(0o700).create(&dir)?;
            fs::write(own, text)?;
            fs::write(dir.join("smb.conf"), main)
        }
    };
    let prepared = tokio::task::spawn_blocking(prepare).await;
    let tried = match prepared {
        Ok(Ok(())) => {
            let copy = dir.join("smb.conf");
            let args = ["-s", &copy.to_string_lossy()];
            let program = Path::new(query::TESTPARM);
            let run = host::run(program, &args, host::MAX_OUTPUT, host::TIMEOUT).await;
            share::effective(run.capture())
        }
        _ => Err(ReadError::Unavailable),
    };
    let own = dir.join("zino.conf");
    let _ = tokio::task::spawn_blocking(move || fs::remove_dir_all(dir)).await;
    // Only the name of the file differs from the real configuration.
    Ok(tried?.replace(&*own.to_string_lossy(), share::OWN_SHARES))
}

/// Change the top directory of a mounted dataset if it still belongs to `before`.
pub(super) fn set_owner(place: &Mounted, before: Owner, after: Owner) -> Result<(), Reason> {
    change_owner(&files::mounted(place)?, before, after)
}

fn change_owner(dir: &File, before: Owner, after: Owner) -> Result<(), Reason> {
    let dir = &files::readable(dir)?;
    let read = || {
        let meta = dir.metadata().map_err(|_| Reason::UnsafeFile)?;
        Ok(Owner {
            uid: meta.uid(),
            gid: meta.gid(),
            mode: meta.mode() & 0o7777,
        })
    };
    if read()? != before {
        return Err(Reason::Stale);
    }
    // With an ACL the group bits are its mask, so a mode would mean something else.
    match rustix::fs::fgetxattr(dir, "system.posix_acl_access", &mut [0_u8; 0][..]) {
        Err(Errno::NODATA | Errno::OPNOTSUPP) => {}
        Ok(_) => return Err(Reason::Unsupported),
        Err(_) => return Err(Reason::UnsafeFile),
    }
    let owner = (Uid::from_raw(after.uid), Gid::from_raw(after.gid));
    // A new owner clears special bits, so the mode comes second.
    rustix::fs::fchown(dir, Some(owner.0), Some(owner.1))
        .and_then(|()| rustix::fs::fchmod(dir, Mode::from_raw_mode(after.mode)))
        .map_err(|_| Reason::CommandFailed)?;
    if read()? == after {
        Ok(())
    } else {
        Err(Reason::Unverified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_whole_or_removed() {
        let base = std::env::temp_dir().join(format!("zino-replace-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir(&base).unwrap();
        let file = base.join("exports.d").join("zino.exports");
        replace(&file, None).unwrap();
        // A leftover of an interrupted try is no obstacle, even as a link.
        std::os::unix::fs::symlink("/dev/null", file.with_file_name(".zino.exports.new")).unwrap();
        for text in ["one\n", "two\n"] {
            replace(&file, Some(text)).unwrap();
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
        }
        let mode = |path: &Path| fs::symlink_metadata(path).unwrap().mode() & 0o7777;
        assert_eq!(mode(&file), 0o644);
        assert_eq!(mode(file.parent().unwrap()), 0o755);
        replace(&file, None).unwrap();
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 0);
        assert!(replace(&base.join("no/dir/file"), Some("")).is_err());
        assert!(
            replace(file.parent().unwrap(), None).is_err(),
            "a directory"
        );
        // Not the root of a mounted dataset.
        let place = Mounted {
            dataset: "tank".into(),
            at: base.to_string_lossy().into_owned(),
        };
        let owner = Owner {
            uid: 0,
            gid: 0,
            mode: 0o755,
        };
        assert_eq!(set_owner(&place, owner, owner), Err(Reason::UnsafeFile));
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_directory_changes_only_from_the_reviewed_state() {
        let path = std::env::temp_dir().join(format!("zino-owner-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o750)).unwrap();
        // As the helper pins a mounted directory.
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH)
            .open(&path)
            .unwrap();
        let meta = dir.metadata().unwrap();
        let before = Owner {
            uid: meta.uid(),
            gid: meta.gid(),
            mode: 0o750,
        };
        let after = Owner {
            mode: 0o2770,
            ..before
        };
        assert_eq!(change_owner(&dir, after, before), Err(Reason::Stale));
        assert_eq!(change_owner(&dir, before, after), Ok(()));
        assert_eq!(dir.metadata().unwrap().mode() & 0o7777, 0o2770);
        fs::remove_dir(&path).unwrap();
    }
}
