//! Zino's exports and Samba shares, version 4 of the protocol (ADR 0033).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use super::datasets::Caller;
use super::grants::Named;
use super::{
    Grants, Payload, Reason, Response, Root, ShareOp, ShareRequest, WithPassphrase, Writing,
    permissions::directory,
};
use zino_core::accounts::{Names, PeoplePlan, PeopleRefused};
use zino_core::change::Target;
use zino_core::dataset::{self, Dataset, Sharing};
use zino_core::native::{NativeText, Told};
use zino_core::query::{self, Query, Run};
use zino_core::share::{
    self, AccountPlan, AccountRefused, Configured, Connection, ExportPlan, Files, NfsRestart,
    NfsSettings, NfsSettingsPlan, OWN_EXPORTS, OWN_NFS_CONF, Reading, Refused, SmbAccounts,
    SmbPlan, key, own_shares, password_fits, write_exports, write_shares,
};
use zino_core::zpool::ReadError;
use zino_system::host::{self, Secret};

pub(super) async fn shares(
    root: &impl Root,
    read_only: bool,
    grants: &Grants,
    request: ShareRequest,
    caller: Caller<'_>,
) -> Response {
    let (granted, missing) = match request.op {
        // The pages warn about shares for accounts without a password.
        ShareOp::SmbUsers => (
            grants.shares() || grants.smb_users(),
            Reason::SmbUsersNotGranted,
        ),
        ShareOp::SmbUser(_) => (grants.smb_users(), Reason::SmbUsersNotGranted),
        ShareOp::MayChangePeople | ShareOp::People(_) => {
            (grants.people(), Reason::PeopleNotGranted)
        }
        _ => (grants.shares(), Reason::SharesNotGranted),
    };
    if !granted {
        return Response::refused(missing);
    }
    let writes = request.op.writes() || matches!(request.op, ShareOp::MayChangePeople);
    if read_only && writes {
        return Response::refused(Reason::ReadOnly);
    }
    match request.op {
        ShareOp::Scope => super::datasets::scope(root, grants).await,
        ShareOp::Connections => Response::of(connections(root).await.map(Payload::Connections)),
        ShareOp::SmbUsers => {
            let changes = grants.smb_users() && !read_only;
            Response::of(smb_users(root, changes).await.map(Payload::Accounts))
        }
        ShareOp::SmbUser(request) => account(root, &request, caller).await.into(),
        ShareOp::MayChangePeople => Response::done(Payload::None),
        ShareOp::People(plan) => people(root, &plan, caller).await.into(),
        ShareOp::Directory(plan) => directory(root, grants, &plan, caller).await.into(),
        ShareOp::Exports(plan) => exports(root, grants, &plan, caller).await.into(),
        ShareOp::NfsServer => match root.nfs_server().await {
            Ok(server) => Response::done(Payload::NfsServer(server)),
            Err(_) => Response::refused(Reason::StatusFailed),
        },
        ShareOp::NfsSettings(plan) => nfs_settings(root, &plan, caller).await.into(),
        ShareOp::RestartNfs(plan) => restart_nfs(root, &plan, caller).await.into(),
        ShareOp::Samba(plan) => samba(root, grants, &plan, caller).await.into(),
    }
}

/// The grant that holds `dataset` still names the same dataset.
pub(super) async fn granted(
    root: &impl Root,
    grants: &Grants,
    dataset: &Target,
) -> Result<(), Reason> {
    let named = grants.covering(&dataset.name).ok_or(Reason::NotGranted)?;
    named.check(root).await.map(drop)
}

/// Why a change did not happen, with every part that was not taken.
pub(super) struct Failure {
    pub(super) reason: Reason,
    /// What a server or the module did not take, or what a loaded key left unmounted.
    pub(super) refused: Vec<String>,
    /// What the command said that failed.
    pub(super) native: Option<NativeText>,
}

impl Failure {
    pub(super) fn telling(self, native: Option<NativeText>) -> Self {
        Self { native, ..self }
    }
}

impl From<Reason> for Failure {
    fn from(reason: Reason) -> Self {
        Self {
            reason,
            refused: Vec::new(),
            native: None,
        }
    }
}

impl From<Result<(), Failure>> for Response {
    fn from(result: Result<(), Failure>) -> Self {
        let Err(failure) = result else {
            return Self::done(Payload::None);
        };
        let payload = match failure.refused.is_empty() {
            true => Payload::None,
            false => Payload::Refused(failure.refused),
        };
        Self::answer(Some(failure.reason), payload).telling(failure.native)
    }
}

/// The files that define shares, every dataset and how OpenZFS shares it itself.
async fn shared_now(
    root: &impl Root,
) -> Result<(Files, BTreeMap<String, Dataset>, BTreeMap<String, Sharing>), Reason> {
    let failed = |_| Reason::StatusFailed;
    let files = root.share_files().await;
    let datasets = dataset::list(root.read(Query::DatasetList).await.capture()).map_err(failed)?;
    let native = dataset::sharing(root.read(Query::Sharing).await.capture()).map_err(failed)?;
    Ok((files, datasets, native))
}

async fn exports(
    root: &impl Root,
    grants: &Grants,
    plan: &ExportPlan,
    caller: Caller<'_>,
) -> Result<(), Failure> {
    let (files, datasets, native) = shared_now(root).await?;
    let reading = Reading {
        files: &files,
        datasets: &datasets,
        native: &native,
    };
    match ExportPlan::inspect(&reading, &plan.changes()) {
        Ok(current) if current == *plan => {}
        Err(Refused::Read(_)) => return Err(Reason::StatusFailed.into()),
        _ => return Err(Reason::Stale.into()),
    }
    for dataset in plan.datasets.values() {
        granted(root, grants, dataset).await?;
    }
    // An export with descendants offers them as well, wherever they come from.
    let changes = plan.changes();
    let offers = changes.values().flatten().map(|offer| &offer.export);
    let deep = offers.filter(|e| e.descendants);
    let mut below = deep.flat_map(|e| dataset::mounted_below(&datasets, &e.path));
    if below.any(|name| grants.covering(name).and_then(Named::bound).is_none()) {
        return Err(Reason::NotGranted.into());
    }
    let lock = caller.ready()?;
    for args in plan.commands() {
        if let Err(native) = root.zfs(args, Secret::Nothing, lock).await {
            return Err(Failure::from(Reason::CommandFailed).telling(native));
        }
    }
    // Nobody may write before files of clients carry no rights here.
    if !plan.settings.is_empty() {
        let now = dataset::sharing(root.read(Query::Sharing).await.capture());
        if !now.is_ok_and(|now| plan.settled(&now)) {
            return Err(Reason::Unverified.into());
        }
    }
    let wanted = write_exports(&plan.after);
    let mut told = Told::default();
    let refused = if root.replace_exports(Some(wanted)).await {
        // Its status says little: it fails because of the entries of others and reports success
        // after skipping an unknown host. Only the server's own table counts.
        told.ok(root.load_exports(lock).await);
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
    told.ok(root.load_exports(lock).await);
    // The reading decides, not the two results.
    let reason = match plan.restored(&files, &root.share_files().await) {
        true => Reason::ExportRefused,
        false => Reason::SharesNotRestored,
    };
    let native = told.0;
    Err(Failure {
        reason,
        refused,
        native,
    })
}

async fn restart_nfs(
    root: &impl Root,
    plan: &NfsRestart,
    caller: Caller<'_>,
) -> Result<(), Failure> {
    match NfsRestart::inspect(&root.share_files().await) {
        Ok(Some(current)) if current == *plan => {}
        Ok(Some(_)) => return Err(Reason::Stale.into()),
        Ok(None) => return Err(Reason::NotAllowed.into()),
        Err(_) => return Err(Reason::StatusFailed.into()),
    }
    if let Err(native) = root.restart_nfs(caller.ready()?).await {
        return Err(Failure::from(Reason::CommandFailed).telling(native));
    }
    match root.share_files().await.nfsd_runs {
        true => Ok(()),
        false => Err(Reason::Unverified.into()),
    }
}

/// The settings that `nfsconf` reads differently, or that none of its files has.
async fn unlike(root: &impl Root, settings: &NfsSettings) -> Vec<String> {
    let mut unlike = Vec::new();
    for (key, wanted) in settings.values() {
        let read = root.read(Query::NfsSetting(key)).await;
        let same = matches!(&read, Run::Success { stdout, .. } if stdout.trim_ascii_end() == wanted.as_bytes());
        if !same {
            unlike.push(format!(
                "{key}={wanted}, because nfsconf reads another value"
            ));
        }
    }
    unlike
}

/// Restart the server and list what it does not run with.
async fn restarted(
    root: &impl Root,
    settings: &NfsSettings,
    lock: &Writing,
    told: &mut Told,
) -> Vec<String> {
    if !told.ok(root.restart_nfs(lock).await) {
        return vec!["all, because the server did not restart".into()];
    }
    let Ok(server) = root.nfs_server().await else {
        return vec!["all, because the server does not say how it runs".into()];
    };
    let (wanted, running) = (settings.values(), server.settings.values());
    let pairs = wanted.into_iter().zip(running);
    let unlike = pairs.filter(|(wanted, running)| wanted != running);
    unlike
        .map(|((key, wanted), (_, now))| {
            format!("{key}={wanted}, because the server runs with {now}")
        })
        .collect()
}

async fn nfs_settings(
    root: &impl Root,
    plan: &NfsSettingsPlan,
    caller: Caller<'_>,
) -> Result<(), Failure> {
    let files = root.share_files().await;
    if !files.nfsd_runs {
        return Err(Reason::NotAllowed.into());
    }
    let running = root.nfs_server().await.map_err(|_| Reason::StatusFailed)?;
    match NfsSettingsPlan::inspect(&files, &running.settings, plan.after.clone()) {
        Ok(current) if current == *plan => {}
        Err(Refused::Read(_)) => return Err(Reason::StatusFailed.into()),
        _ => return Err(Reason::Stale.into()),
    }
    let lock = caller.ready()?;
    let mut restarts = false;
    let mut told = Told::default();
    let refused = if root.replace_nfs_conf(Some(plan.after.write())).await {
        let refused = unlike(root, &plan.after).await;
        restarts = refused.is_empty();
        match restarts {
            true => restarted(root, &plan.after, lock, &mut told).await,
            false => refused,
        }
    } else {
        vec!["all, because the file could not be written".into()]
    };
    if refused.is_empty() {
        return Ok(());
    }
    let former = |files: &Files| {
        let files = files.nfs_conf.as_ref().ok()?;
        let own = files.iter().find(|(path, _)| path == OWN_NFS_CONF);
        Some(own.map(|(_, text)| text.clone()))
    };
    let saved = former(&files);
    root.replace_nfs_conf(saved.clone().flatten()).await;
    if restarts {
        told.ok(root.restart_nfs(lock).await);
    }
    // The readings decide, not the results. What waited in the files counts since the restart.
    let now = root.share_files().await;
    let configured = files.nfs_conf.as_deref().map(Configured::read);
    let runs = root.nfs_server().await.is_ok_and(|now| {
        let waited = running
            .settings
            .clone()
            .with(&configured.unwrap_or_default());
        now.settings == running.settings || now.settings == waited
    });
    let reason = match now.nfsd_runs && former(&now) == saved && runs {
        true => Reason::SettingsRefused,
        false => Reason::SharesNotRestored,
    };
    let native = told.0;
    Err(Failure {
        reason,
        refused,
        native,
    })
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
    let (files, datasets, native) = shared_now(root).await?;
    let reading = Reading {
        files: &files,
        datasets: &datasets,
        native: &native,
    };
    let configuration = async || share::effective(root.read(Query::Samba).await.capture());
    let former = configuration().await;
    match SmbPlan::inspect(&reading, former.as_deref().map_err(|e| *e), &plan.changes()) {
        Ok(current) if current == *plan => {}
        Err(Refused::Read(_)) => return Err(Reason::StatusFailed.into()),
        _ => return Err(Reason::Stale.into()),
    }
    let former = former.unwrap_or_default();
    for dataset in plan.datasets.values() {
        granted(root, grants, dataset).await?;
    }
    // A wrong value would keep `smbd` from its next start, so nothing is replaced before.
    let wanted = write_shares(&plan.after);
    let refused = match root.try_shares(wanted.clone()).await {
        Ok(tried) => plan.refused(&former, &tried),
        Err(_) => vec!["all, because Samba's check failed".into()],
    };
    if !refused.is_empty() {
        return Err(Failure {
            refused,
            ..Reason::SharesRefused.into()
        });
    }
    let lock = caller.ready()?;
    let load = async || {
        let closing = plan.closing().into_iter().map(str::to_owned).collect();
        match files.smbd_runs {
            true => root.load_shares(closing, lock).await,
            false => Ok(()),
        }
    };
    let mut told = Told::default();
    let refused = if !root.replace_shares(Some(wanted)).await {
        vec!["all, because the file could not be written".into()]
    } else if !told.ok(load().await) {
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
    let restored = told.ok(load().await) && configuration().await.is_ok_and(|now| now == former);
    let reason = match restored {
        true => Reason::SharesRefused,
        false => Reason::SharesNotRestored,
    };
    let native = told.0;
    Err(Failure {
        reason,
        refused,
        native,
    })
}

/// The accounts of the host, those that Samba knows and the shortest password it wants.
async fn accounts_now(
    root: &impl Root,
) -> Result<(Names, BTreeMap<String, bool>, usize, bool), Reason> {
    let failed = |_| Reason::StatusFailed;
    let configuration =
        share::effective(root.read(Query::Samba).await.capture()).map_err(failed)?;
    if !share::own_database(&configuration) {
        return Err(Reason::Unsupported);
    }
    Ok((
        Names::parse(root.read(Query::Users).await.capture()).map_err(failed)?,
        share::entries(root.read(Query::SmbAccounts).await.capture()).map_err(failed)?,
        share::minimum(root.read(Query::SmbMinimum).await.capture()).map_err(failed)?,
        share::password_sync(Ok(&configuration)),
    ))
}

/// Which people can sign in over SMB.
async fn smb_users(root: &impl Root, changes: bool) -> Result<SmbAccounts, Reason> {
    let (users, mut entries, minimum, _) = accounts_now(root).await?;
    entries.retain(|name, _| users.person(name).is_some());
    Ok(SmbAccounts {
        entries,
        minimum,
        changes,
    })
}

async fn account(
    root: &impl Root,
    request: &WithPassphrase<AccountPlan>,
    caller: Caller<'_>,
) -> Result<(), Failure> {
    let plan = &request.plan;
    if !request.passphrase_fits(plan.needs_password()) {
        return Err(Reason::BadRequest.into());
    }
    let (users, entries, minimum, synced) = accounts_now(root).await?;
    let groups = Names::parse(root.read(Query::Groups).await.capture());
    let groups = groups.map_err(|_| Reason::StatusFailed)?;
    match AccountPlan::inspect(&users, &groups, &entries, synced, &plan.name, plan.action) {
        Ok(current) if current == *plan => {}
        Err(AccountRefused::PasswordSync) => return Err(Reason::PasswordSync.into()),
        Err(AccountRefused::NoPerson) => return Err(Reason::NoPerson.into()),
        _ => return Err(Reason::Stale.into()),
    }
    let password = request.passphrase.as_ref();
    if password.is_some_and(|password| !password_fits(password, minimum)) {
        return Err(Reason::PasswordRefused.into());
    }
    let lock = caller.ready()?;
    let secret = password.map_or(Secret::Nothing, Secret::Given);
    if let Err(native) = root.smbpasswd(plan.args(), secret, lock).await {
        return Err(Failure::from(Reason::CommandFailed).telling(native));
    }
    let now = share::entries(root.read(Query::SmbAccounts).await.capture());
    match now.is_ok_and(|now| now.get(&plan.name).copied() == plan.after()) {
        true => Ok(()),
        false => Err(Reason::Unverified.into()),
    }
}

/// The accounts and groups of the host.
async fn people_now(root: &impl Root) -> Result<(Names, Names), Reason> {
    let read = async |query| {
        Names::parse(root.read(query).await.capture()).map_err(|_| Reason::StatusFailed)
    };
    Ok((read(Query::Users).await?, read(Query::Groups).await?))
}

async fn people(root: &impl Root, plan: &PeoplePlan, caller: Caller<'_>) -> Result<(), Failure> {
    let (users, groups) = people_now(root).await?;
    let group = plan.group.as_ref().map(|(name, _)| name.as_str());
    match PeoplePlan::inspect(&users, &groups, plan.action, &plan.name, group) {
        Ok(current) if current == *plan => {}
        Err(PeopleRefused::Name) => return Err(Reason::BadRequest.into()),
        Err(PeopleRefused::Taken) => return Err(Reason::Exists.into()),
        Err(PeopleRefused::NoPerson) => return Err(Reason::NoPerson.into()),
        Err(PeopleRefused::SystemGroup) => return Err(Reason::SystemGroup.into()),
        Ok(_) | Err(PeopleRefused::Unchanged) => return Err(Reason::Stale.into()),
    }
    let lock = caller.ready()?;
    let (program, args) = plan.command();
    if let Err(native) = root.change_people(program, args, lock).await {
        return Err(Failure::from(Reason::CommandFailed).telling(native));
    }
    match people_now(root).await {
        Ok((users, groups)) if plan.done(&users, &groups) => Ok(()),
        _ => Err(Reason::Unverified.into()),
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

    #[test]
    fn only_a_failure_with_parts_names_them() {
        let payload = |failure| Response::from(Err(failure)).payload;
        assert_eq!(payload(Reason::Stale.into()), Payload::None);
        let refused = vec!["a".to_owned()];
        let failure = Failure {
            reason: Reason::Stale,
            refused: refused.clone(),
            native: None,
        };
        assert_eq!(payload(failure), Payload::Refused(refused));
    }
}
