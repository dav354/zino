//! Zino's exports and Samba shares, version 4 of the protocol (ADR 0033).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use super::datasets::Caller;
use super::grants::{covering, recheck};
use super::{
    Grants, Payload, Reason, Response, Root, ShareOp, ShareRequest, WithPassphrase,
    permissions::directory,
};
use zino_core::accounts::{Names, PeoplePlan, PeopleRefused};
use zino_core::change::Target;
use zino_core::dataset;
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
    let (granted, missing) = match request.op {
        // The pages warn about shares for accounts without a password.
        ShareOp::Accounts => (
            grants.shares() || grants.smb_users(),
            Reason::AccountsNotGranted,
        ),
        ShareOp::Account(_) => (grants.smb_users(), Reason::AccountsNotGranted),
        ShareOp::MayChangePeople | ShareOp::People(_) => {
            (grants.accounts(), Reason::PeopleNotGranted)
        }
        _ => (grants.shares(), Reason::SharesNotGranted),
    };
    if !granted {
        return Response::refused(missing);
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
        ShareOp::MayChangePeople => Response::done(Payload::None),
        ShareOp::People(plan) => match people(root, &plan, caller).await {
            Ok(()) => Response::done(Payload::None),
            Err(reason) => Response::refused(reason),
        },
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
pub(super) async fn granted(
    root: &impl Root,
    grants: &Grants,
    dataset: &Target,
) -> Result<(), Reason> {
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
    // An export with descendants offers them as well, wherever they come from.
    let changes = plan.changes();
    let deep = changes.values().flatten().filter(|e| e.descendants);
    let mut below = deep.flat_map(|e| dataset::mounted_below(&datasets, &e.path));
    if below.any(|name| covering(grants.datasets(), name).is_none()) {
        return Err(plain(Reason::NotGranted));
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
        let refused = plan.refused(&files, &root.share_files().await);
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

/// The accounts and groups of the host.
async fn people_now(root: &impl Root) -> Result<(Names, Names), Reason> {
    let read = async |query| {
        Names::parse(root.read(query).await.capture()).map_err(|_| Reason::StatusFailed)
    };
    Ok((read(Query::Users).await?, read(Query::Groups).await?))
}

async fn people(root: &impl Root, plan: &PeoplePlan, caller: Caller<'_>) -> Result<(), Reason> {
    let (users, groups) = people_now(root).await?;
    let group = plan.group.as_ref().map(|(name, _)| name.as_str());
    match PeoplePlan::inspect(&users, &groups, plan.action, &plan.name, group) {
        Ok(current) if current == *plan => {}
        Err(PeopleRefused::Name) => return Err(Reason::BadRequest),
        Err(PeopleRefused::Taken) => return Err(Reason::Exists),
        Err(PeopleRefused::NoPerson) => return Err(Reason::NoPerson),
        Err(PeopleRefused::SystemGroup) => return Err(Reason::SystemGroup),
        Ok(_) | Err(PeopleRefused::Unchanged) => return Err(Reason::Stale),
    }
    let lock = caller.writing.ok_or(Reason::LockFailed)?;
    if !(caller.connected)() {
        return Err(Reason::NotAllowed);
    }
    let (program, args) = plan.command();
    if !root.change_people(program, args, lock).await {
        return Err(Reason::CommandFailed);
    }
    match people_now(root).await {
        Ok((users, groups)) if plan.done(&users, &groups) => Ok(()),
        _ => Err(Reason::Unverified),
    }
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

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt;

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
        fs::remove_dir_all(&base).unwrap();
    }
}
