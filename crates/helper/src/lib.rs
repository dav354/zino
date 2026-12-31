//! The write helper (ADR 0022).
//!
//! Started by systemd or with `sudo`, it serves one account over `/run/zino/<uid>.sock`.
//! Every connection carries one JSON request and gets one JSON response. The
//! helper validates the pool and the expected state against its own root
//! reading and runs a fixed `zpool` or `zfs` argument vector.
//!
//! Version 1 carries scrub and TRIM. Version 2 carries dataset operations,
//! available only with an explicit `--datasets` subtree (ADR 0023). Version 3
//! reads the SMART data of a pool member (ADR 0041). Version 4 changes shares and needs
//! `--shares` as well (ADR 0033). Version 5 verifies a sign-in for the installed service (ADR 0049).
//! Version 6 changes module parameters and needs `--module-parameters` (ADR 0051). Version 7
//! changes timers and needs `--schedules` (ADR 0006). Version 9 enables features of a pool and needs
//! `--pool-upgrade` for it (ADR 0055).

mod datasets;
mod disk;
mod files;
mod grants;
mod jobs;
mod lock;
mod maintenance;
mod parameters;
mod permissions;
mod policies;
mod protocol;
mod reply;
mod schedules;
mod settings;
mod shares;
mod sign_in;
mod socket;
mod upgrade;

pub use reply::{Operation, Reply};

pub use grants::{GrantError, Grants, Restore, resolve};
pub use jobs::{FileCommand, FilesFailed, Jobs, Mounted, Running, StopJob};
pub use lock::{WriteLock, Writing};
pub use parameters::Places;
pub use permissions::Before;
pub use protocol::fits_apply;
use protocol::{
    DATASET_VERSION, DISK_VERSION, PARAMETER_VERSION, SCHEDULE_VERSION, SETTINGS_VERSION,
    SHARE_VERSION, SIGN_IN_VERSION, UPGRADE_VERSION, VERSION,
};
pub use protocol::{
    DatasetOp, DatasetRequest, DiskRequest, Grant, MAX_REQUEST, ParameterOp, ParameterRequest,
    Payload, Request, Response, ScheduleOp, ScheduleRequest, Scope, SettingsOp, SettingsRequest,
    ShareOp, ShareRequest, SignInRequest, UpgradeOp, UpgradeRequest, WithPassphrase, Write, fits,
};
pub use settings::person_settings;
pub use sign_in::Found;
pub use socket::{
    Entry, Listen, SOCKET_DIR, StartError, Unreachable, answer, bind, call, serve, socket_path,
};

use std::future::Future;
use std::io;
use std::os::fd::AsFd;
use std::path::Path;
use std::time::{Duration, Instant};

use datasets::Caller;
use serde::Deserialize;

use zino_core::accounts::valid_account_name;
use zino_core::acl::Permissions;
use zino_core::change::Passphrase;
use zino_core::config::PersonFile;
use zino_core::dataset::{FileFacts, RestoreInput};
use zino_core::native::Wrote;
use zino_core::parameter::{self, ModuleFiles};
use zino_core::query::{self, Query, Run, Runner};
use zino_core::reason::Reason;
use zino_core::schedule::selftest::{self, UnitFile};
use zino_core::schedule::{self, snapshots, timer};
use zino_core::share::{self, Files, NfsServer};
use zino_core::upgrade as features;
use zino_core::zpool::ReadError;
use zino_system::host::{self, Native, OpenZfs, Secret};
use zino_system::metrics::Device;
use zino_system::own::TimerFiles;
use zino_system::pam::LoginError;

/// Native access as root. The live implementation is [`System`].
pub trait Root: Send + Sync + 'static {
    fn status(&self) -> impl Future<Output = Run> + Send;
    /// A native write under the write lock. It runs to completion even if the
    /// helper goes away (ADR 0030).
    fn zpool(&self, args: Vec<String>, lock: &Writing) -> impl Future<Output = Wrote> + Send;
    /// Like [`Self::zpool`], for commands of which some read a passphrase.
    fn zfs(
        &self,
        args: Vec<String>,
        secret: Secret<'_, Passphrase>,
        lock: &Writing,
    ) -> impl Future<Output = Wrote> + Send;
    /// One of the fixed read queries, as root.
    fn read(&self, query: Query) -> impl Future<Output = Run> + Send;
    /// Check a restore source and its target directory, which `peer`, if any, must be able to write.
    fn inspect_file(
        &self,
        _input: RestoreInput,
        _mountpoint: String,
        _peer: Option<Peer>,
    ) -> impl Future<Output = Result<FileFacts, Reason>> + Send {
        std::future::ready(Err(Reason::UnsafeFile))
    }
    fn stage_file(
        &self,
        _input: RestoreInput,
        _mountpoint: String,
        _expected: FileFacts,
        _deadline: Instant,
        _peer: Option<Peer>,
    ) -> impl Future<Output = Result<Publication, Reason>> + Send {
        std::future::ready(Err(Reason::RestoreFailed))
    }
    /// Whether a filesystem can be mounted at `path` without hiding or following anything.
    fn check_mountpoint(&self, _path: String) -> impl Future<Output = Result<(), Reason>> + Send {
        std::future::ready(Err(Reason::UnsafeMountpoint))
    }
    /// A directory for the mount of the copy that a job with this ID makes.
    fn private_directory(&self, _job: u64) -> Result<String, Reason> {
        Err(Reason::CommandFailed)
    }
    /// Work on the files of `source` until the command ends or `job` stops it.
    fn on_files(
        &self,
        _command: FileCommand,
        _source: &Mounted,
        _job: &Running,
    ) -> impl Future<Output = Result<(), FilesFailed>> + Send {
        std::future::ready(Err(Reason::CommandFailed.into()))
    }
    /// The files that define shares, and what the servers offer.
    fn share_files(&self) -> impl Future<Output = Files> + Send;
    /// Replace Zino's exports, or remove the file.
    fn replace_exports(&self, text: Option<String>) -> impl Future<Output = bool> + Send;
    /// Let the NFS server load every file with exports.
    fn load_exports(&self, lock: &Writing) -> impl Future<Output = Wrote> + Send;
    /// Restart the NFS server.
    fn restart_nfs(&self, lock: &Writing) -> impl Future<Output = Wrote> + Send;
    /// The running NFS server and its clients.
    fn nfs_server(&self) -> impl Future<Output = Result<NfsServer, ReadError>> + Send;
    /// Replace Zino's settings of the NFS server, or remove the file.
    fn replace_nfs_conf(&self, text: Option<String>) -> impl Future<Output = bool> + Send;
    /// Samba's whole configuration as it would be with `text` as Zino's file.
    fn try_shares(&self, text: String) -> impl Future<Output = Result<String, ReadError>> + Send;
    /// Replace Zino's Samba shares, or remove the file.
    fn replace_shares(&self, text: Option<String>) -> impl Future<Output = bool> + Send;
    /// Let the running Samba server load its files, and disconnect the clients of `closing`.
    fn load_shares(
        &self,
        closing: Vec<String>,
        lock: &Writing,
    ) -> impl Future<Output = Wrote> + Send;
    /// Run `smbpasswd`, with a password for its standard input if it asks for one.
    fn smbpasswd(
        &self,
        args: Vec<String>,
        secret: Secret<'_, Passphrase>,
        lock: &Writing,
    ) -> impl Future<Output = Wrote> + Send;
    /// Run one of the native commands for accounts and groups.
    fn change_people(
        &self,
        program: &'static str,
        args: Vec<String>,
        lock: &Writing,
    ) -> impl Future<Output = Wrote> + Send;
    /// The files that schedule maintenance.
    fn schedule_files(&self) -> impl Future<Output = schedule::Files> + Send {
        std::future::ready(schedule::Files::new())
    }
    /// What tells which disks have self-tests of Zino, and names for the disks behind `paths`.
    fn self_tests(&self, _paths: Vec<String>) -> impl Future<Output = selftest::Host> + Send {
        std::future::ready(selftest::Host::empty())
    }
    /// Replace one of Zino's unit files, or remove it.
    fn replace_unit(
        &self,
        _unit: &'static UnitFile,
        _text: Option<&'static str>,
    ) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }
    /// Zino's file for sanoid, and the units that run it.
    fn snapshots(&self) -> impl Future<Output = snapshots::Host> + Send {
        std::future::ready(snapshots::Host::empty())
    }
    /// Let sanoid read these policies and say what it would do. It changes nothing.
    fn try_policies(&self, _text: String) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }
    /// Replace Zino's file for sanoid, or remove it with its directory.
    fn replace_policies(&self, _text: Option<String>) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }
    /// The directory of the units with Zino's files for timers.
    fn timer_files(&self) -> io::Result<TimerFiles> {
        Err(io::ErrorKind::NotFound.into())
    }
    /// Switch a timer on or off with `systemctl`, or let systemd read its files again.
    fn systemctl(&self, _args: Vec<String>, _lock: &Writing) -> impl Future<Output = Wrote> + Send {
        std::future::ready(Err(None))
    }
    /// The directories of the running module and of Zino's file with parameters.
    fn module_places(&self) -> Result<Places, Reason> {
        Err(Reason::StatusFailed)
    }
    /// The files that tell and set the parameters of the ZFS module.
    fn module_files(&self) -> impl Future<Output = ModuleFiles> + Send {
        std::future::ready(ModuleFiles::default())
    }
    /// What the host says about the features of pools.
    fn features(&self) -> impl Future<Output = features::Host> + Send {
        std::future::ready(features::Host::default())
    }
    /// Give the running module one value. Only reading it back tells whether it took it.
    fn write_parameter(
        &self,
        places: &Places,
        name: String,
        value: String,
        lock: &Writing,
    ) -> impl Future<Output = bool> + Send {
        parameters::write(places, name, value, lock)
    }
    /// Who may use the top directory of a mounted dataset.
    fn permissions(
        &self,
        place: Mounted,
    ) -> impl Future<Output = Result<Permissions, Reason>> + Send;
    /// Change the top directory of a mounted dataset if it is still as `before`.
    fn set_permissions(
        &self,
        place: Mounted,
        before: Before,
        after: Permissions,
    ) -> impl Future<Output = Result<(), Reason>> + Send;
    /// The output of `smartctl` for the disk behind a device node.
    fn smart(&self, path: String) -> impl Future<Output = Run> + Send;
    /// The host's largest record size in bytes.
    fn max_recordsize(&self) -> impl Future<Output = Option<u64>> + Send;
    /// The account `name` and what its groups allow now.
    fn account(&self, _name: String) -> impl Future<Output = Option<Found>> + Send {
        std::future::ready(None)
    }
    /// Read or change the settings of this account, with its rights.
    fn person_settings(
        &self,
        _name: String,
        _op: SettingsOp,
    ) -> impl Future<Output = Result<PersonFile, Reason>> + Send {
        std::future::ready(Err(Reason::SettingsUnreachable))
    }
    /// Whether this is its password and the account may be used.
    fn verify(
        &self,
        _name: String,
        _password: Passphrase,
    ) -> impl Future<Output = Result<(), LoginError>> + Send {
        std::future::ready(Err(LoginError::Rejected))
    }
}

type Publish = dyn FnOnce(&dyn Fn() -> bool) -> Result<(), Reason> + Send;

/// A verified but not yet named copy.
pub struct Publication(Box<Publish>);

impl Publication {
    pub fn new(
        publish: impl FnOnce(&dyn Fn() -> bool) -> Result<(), Reason> + Send + 'static,
    ) -> Self {
        Self(Box::new(publish))
    }

    fn finish(self, connected: &dyn Fn() -> bool) -> Result<(), Reason> {
        (self.0)(connected)
    }
}

/// Fixed absolute paths, a cleared environment and the usual limits.
pub struct System;

/// Run a native write. Each caller says whether the command reads a secret (ADR 0058).
async fn write(
    program: &str,
    args: Vec<String>,
    secret: Secret<'_, [u8]>,
    lock: &Writing,
) -> Wrote {
    host::write(Native {
        program: Path::new(program),
        args,
        secret,
        runtime: Path::new(SOCKET_DIR),
        lock: lock.as_fd(),
    })
    .await
}

impl Root for System {
    async fn status(&self) -> Run {
        OpenZfs.run(Query::TaskStatus).await
    }

    async fn zpool(&self, args: Vec<String>, lock: &Writing) -> Wrote {
        write(query::ZPOOL, args, Secret::Nothing, lock).await
    }

    async fn zfs(
        &self,
        args: Vec<String>,
        secret: Secret<'_, Passphrase>,
        lock: &Writing,
    ) -> Wrote {
        write(query::ZFS, args, secret.map(Passphrase::bytes), lock).await
    }

    async fn read(&self, query: Query) -> Run {
        OpenZfs.run(query).await
    }

    async fn inspect_file(
        &self,
        input: RestoreInput,
        mountpoint: String,
        peer: Option<Peer>,
    ) -> Result<FileFacts, Reason> {
        tokio::task::spawn_blocking(move || files::check(&input, &mountpoint, peer.as_ref()))
            .await
            .map_err(|_| Reason::RestoreFailed)?
    }

    async fn stage_file(
        &self,
        input: RestoreInput,
        mountpoint: String,
        expected: FileFacts,
        deadline: Instant,
        peer: Option<Peer>,
    ) -> Result<Publication, Reason> {
        let staged = tokio::task::spawn_blocking(move || {
            files::stage(&input, &mountpoint, &expected, deadline, peer)
        })
        .await
        .map_err(|_| Reason::RestoreFailed)??;
        Ok(Publication::new(move |connected| staged.publish(connected)))
    }

    async fn check_mountpoint(&self, path: String) -> Result<(), Reason> {
        tokio::task::spawn_blocking(move || files::mountpoint(&path))
            .await
            .map_err(|_| Reason::UnsafeMountpoint)?
    }

    fn private_directory(&self, job: u64) -> Result<String, Reason> {
        jobs::private_directory(&Path::new(SOCKET_DIR).join("copy"), 0, job)
    }

    async fn on_files(
        &self,
        command: FileCommand,
        source: &Mounted,
        job: &Running,
    ) -> Result<(), FilesFailed> {
        jobs::run(command, source, job).await
    }

    async fn share_files(&self) -> Files {
        OpenZfs.share_files().await
    }

    async fn replace_exports(&self, text: Option<String>) -> bool {
        replace(share::OWN_EXPORTS, text).await
    }

    async fn load_exports(&self, lock: &Writing) -> Wrote {
        write(query::EXPORTFS, vec!["-ra".into()], Secret::Nothing, lock).await
    }

    async fn schedule_files(&self) -> schedule::Files {
        OpenZfs.schedule_files().await
    }

    async fn self_tests(&self, paths: Vec<String>) -> selftest::Host {
        OpenZfs.self_tests(paths).await
    }

    async fn replace_unit(&self, unit: &'static UnitFile, text: Option<&'static str>) -> bool {
        replace(unit.path, text.map(str::to_owned)).await
    }

    async fn snapshots(&self) -> snapshots::Host {
        OpenZfs.snapshots().await
    }

    async fn try_policies(&self, text: String) -> bool {
        policies::accepted(Path::new(SOCKET_DIR), text).await
    }

    async fn replace_policies(&self, text: Option<String>) -> bool {
        policies::replace(Path::new(snapshots::CONFIG), text).await
    }

    fn timer_files(&self) -> io::Result<TimerFiles> {
        TimerFiles::open(Path::new(timer::DIRECTORY), 0)
    }

    async fn systemctl(&self, args: Vec<String>, lock: &Writing) -> Wrote {
        write(query::SYSTEMCTL, args, Secret::Nothing, lock).await
    }

    async fn restart_nfs(&self, lock: &Writing) -> Wrote {
        let args = share::NfsRestart::ARGS.map(str::to_owned);
        self.systemctl(args.to_vec(), lock).await
    }

    async fn nfs_server(&self) -> Result<NfsServer, ReadError> {
        let read = tokio::task::spawn_blocking(|| host::nfs_server(Path::new(share::NFSD_DIR)));
        read.await.unwrap_or(Err(ReadError::Unavailable))
    }

    async fn replace_nfs_conf(&self, text: Option<String>) -> bool {
        replace(share::OWN_NFS_CONF, text).await
    }

    async fn try_shares(&self, text: String) -> Result<String, ReadError> {
        shares::try_shares(Path::new(SOCKET_DIR), text).await
    }

    async fn replace_shares(&self, text: Option<String>) -> bool {
        replace(share::OWN_SHARES, text).await
    }

    async fn load_shares(&self, closing: Vec<String>, lock: &Writing) -> Wrote {
        let control = async |args: &[&str]| {
            let args = ["smbd"].iter().chain(args).map(|a| (*a).to_owned());
            write(query::SMBCONTROL, args.collect(), Secret::Nothing, lock).await
        };
        let mut done = control(&["reload-config"]).await;
        for share in &closing {
            done = done.and(control(&["close-share", share]).await);
        }
        done
    }

    async fn smbpasswd(
        &self,
        args: Vec<String>,
        secret: Secret<'_, Passphrase>,
        lock: &Writing,
    ) -> Wrote {
        let lines = secret.given().map(Passphrase::twice);
        let secret = match &lines {
            Some(lines) => Secret::Given(lines.0.as_slice()),
            None => secret.map(Passphrase::bytes),
        };
        write(query::SMBPASSWD, args, secret, lock).await
    }

    async fn change_people(
        &self,
        program: &'static str,
        args: Vec<String>,
        lock: &Writing,
    ) -> Wrote {
        write(program, args, Secret::Nothing, lock).await
    }

    fn module_places(&self) -> Result<Places, Reason> {
        let configuration = Path::new(parameter::CONFIGURATION[0]);
        Places::open(Path::new(parameter::DIRECTORY), configuration, 0)
    }

    async fn module_files(&self) -> ModuleFiles {
        OpenZfs.module_files().await
    }

    async fn features(&self) -> features::Host {
        OpenZfs.features().await
    }

    async fn permissions(&self, place: Mounted) -> Result<Permissions, Reason> {
        tokio::task::spawn_blocking(move || permissions::read(&place))
            .await
            .map_err(|_| Reason::UnsafeFile)?
    }

    async fn set_permissions(
        &self,
        place: Mounted,
        before: Before,
        after: Permissions,
    ) -> Result<(), Reason> {
        tokio::task::spawn_blocking(move || permissions::set(&place, &before, &after))
            .await
            .map_err(|_| Reason::Unverified)?
    }

    async fn smart(&self, path: String) -> Run {
        let find = tokio::task::spawn_blocking(move || Device::find(&path)).await;
        match find.ok().flatten() {
            Some(disk) => host::smart(&disk.node()).await,
            None => Run::Error(ReadError::CommandFailed),
        }
    }

    async fn max_recordsize(&self) -> Option<u64> {
        OpenZfs.max_recordsize()
    }

    async fn account(&self, name: String) -> Option<Found> {
        sign_in::account(name).await
    }

    async fn person_settings(&self, name: String, op: SettingsOp) -> Result<PersonFile, Reason> {
        settings::of(name, op).await
    }

    async fn verify(&self, name: String, password: Passphrase) -> Result<(), LoginError> {
        sign_in::verify(name, password).await
    }
}

async fn replace(path: &'static str, text: Option<String>) -> bool {
    let replace = move || shares::replace(Path::new(path), text.as_deref());
    let replaced = tokio::task::spawn_blocking(replace).await;
    replaced.is_ok_and(|result| result.is_ok())
}

/// Only the version decides which request type to accept.
#[derive(Deserialize)]
struct Envelope {
    version: u32,
}

/// Decode the payload once, after selecting its protocol by version.
enum Incoming {
    Maintenance(Request),
    Dataset(DatasetRequest),
    Disk(DiskRequest),
    Share(ShareRequest),
    SignIn(SignInRequest),
    Parameter(ParameterRequest),
    Schedule(ScheduleRequest),
    Settings(SettingsRequest),
    Upgrade(UpgradeRequest),
}

impl Incoming {
    fn decode(line: &[u8]) -> Result<Self, Reason> {
        let Envelope { version } = serde_json::from_slice(line).map_err(|_| Reason::BadRequest)?;
        match version {
            VERSION => serde_json::from_slice(line).map(Self::Maintenance),
            DATASET_VERSION => serde_json::from_slice(line).map(Self::Dataset),
            DISK_VERSION => serde_json::from_slice(line).map(Self::Disk),
            SHARE_VERSION => serde_json::from_slice(line).map(Self::Share),
            SIGN_IN_VERSION => serde_json::from_slice(line).map(Self::SignIn),
            PARAMETER_VERSION => serde_json::from_slice(line).map(Self::Parameter),
            SCHEDULE_VERSION => serde_json::from_slice(line).map(Self::Schedule),
            SETTINGS_VERSION => serde_json::from_slice(line).map(Self::Settings),
            UPGRADE_VERSION => serde_json::from_slice(line).map(Self::Upgrade),
            _ => return Err(Reason::UnsupportedVersion),
        }
        .map_err(|_| Reason::BadRequest)
        .and_then(|incoming| match &incoming {
            Self::Dataset(request) if !request.well_formed() => Err(Reason::BadRequest),
            _ if !incoming.person().is_none_or(valid_account_name) => Err(Reason::BadRequest),
            _ => Ok(incoming),
        })
    }

    /// Who asked for a change, as `serve` says.
    fn person(&self) -> Option<&str> {
        match self {
            Self::Maintenance(request) => request.person.as_deref(),
            Self::Dataset(request) => request.person.as_deref(),
            Self::Share(request) => request.person.as_deref(),
            Self::Parameter(request) => request.person.as_deref(),
            Self::Schedule(request) => request.person.as_deref(),
            Self::Settings(request) => Some(&request.person),
            Self::Upgrade(request) => request.person.as_deref(),
            Self::Disk(_) | Self::SignIn(_) => None,
        }
    }

    fn reply_limit(&self) -> u64 {
        match self {
            Self::Maintenance(request) => request.reply_limit(),
            Self::Dataset(request) => request.reply_limit(),
            Self::Disk(request) => request.reply_limit(),
            Self::Share(request) => request.reply_limit(),
            Self::SignIn(request) => request.reply_limit(),
            Self::Parameter(request) => request.reply_limit(),
            Self::Schedule(request) => request.reply_limit(),
            Self::Settings(request) => request.reply_limit(),
            Self::Upgrade(request) => request.reply_limit(),
        }
    }

    /// Whether this request may change native state and so takes the write lock.
    fn writes(&self) -> bool {
        match self {
            Self::Maintenance(request) => request.op != "hello",
            Self::Dataset(request) => request.op.writes(),
            // The settings of a person are no native state.
            Self::Disk(_) | Self::SignIn(_) | Self::Settings(_) => false,
            Self::Share(request) => request.op.writes(),
            Self::Parameter(request) => request.writes(),
            Self::Schedule(request) => request.writes(),
            Self::Upgrade(request) => request.writes(),
        }
    }

    async fn run(
        self,
        root: &impl Root,
        read_only: bool,
        grants: &Grants,
        lock: &WriteLock,
        caller: Caller<'_>,
    ) -> Response {
        let writing = match self.writes() && !read_only {
            true => match lock.acquire() {
                Ok(writing) => Some(writing),
                Err(reason) => return refusal(read_only, reason),
            },
            false => None,
        };
        let caller = Caller {
            writing: writing.as_ref(),
            ..caller
        };
        Response {
            read_only,
            ..self.answer(root, read_only, grants, caller).await
        }
    }

    async fn answer(
        self,
        root: &impl Root,
        read_only: bool,
        grants: &Grants,
        mut caller: Caller<'_>,
    ) -> Response {
        let request = match self {
            Self::Maintenance(request) => {
                return maintenance::maintain(root, read_only, caller.writing, request).await;
            }
            Self::Disk(request) => return disk::read(root, request).await,
            Self::Share(request) => {
                return shares::shares(root, read_only, grants, request, caller).await;
            }
            Self::Parameter(request) => {
                return parameters::parameters(root, read_only, grants, request, caller).await;
            }
            Self::Schedule(request) => {
                return schedules::schedules(root, read_only, grants, request, caller).await;
            }
            Self::Upgrade(request) => {
                return upgrade::upgrade(root, read_only, grants, request, caller).await;
            }
            Self::Dataset(request) => request,
            // The socket answers these itself.
            Self::SignIn(_) | Self::Settings(_) => return Response::refused(Reason::NotAllowed),
        };
        let person = request.person.clone();
        caller.person = person.as_deref();
        let apply = matches!(request.op, DatasetOp::Restore(_));
        let budget = match request.op {
            DatasetOp::Compare(_) | DatasetOp::RestorePreview(_) => Some(Duration::from_secs(30)),
            DatasetOp::Restore(_) => Some(Duration::from_secs(110)),
            _ => None,
        };
        caller.deadline += budget.unwrap_or_default();
        let deadline = caller.deadline;
        let work = datasets::datasets(root, read_only, grants, request, caller);
        if budget.is_some() {
            tokio::time::timeout_at(deadline.into(), work)
                .await
                .unwrap_or_else(|_| {
                    Response::refused(if apply {
                        Reason::RestoreTimeout
                    } else {
                        Reason::TimedOut
                    })
                })
        } else {
            work.await
        }
    }
}

/// Validate one request and run at most one command.
pub async fn handle(root: &impl Root, read_only: bool, grants: &Grants, line: &[u8]) -> Response {
    match Incoming::decode(line) {
        Ok(request) => {
            let (writing, peer) = (WriteLock::alone(), Peer::current());
            let caller = Caller::new(None, &peer, &|| true);
            request.run(root, read_only, grants, &writing, caller).await
        }
        Err(reason) => refusal(read_only, reason),
    }
}

/// The credentials of the process at the other end of the socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub uid: u32,
    pub gid: u32,
    /// Supplementary groups, or `None` if the kernel did not report them.
    pub groups: Option<Vec<u32>>,
}

impl Peer {
    /// This process, for requests that do not come through the socket.
    pub fn current() -> Self {
        let (uid, gid) = host::ids();
        Self {
            uid,
            gid,
            groups: files::own_groups().ok(),
        }
    }
}

fn refusal(read_only: bool, reason: Reason) -> Response {
    Response {
        read_only,
        ..Response::refused(reason)
    }
}
