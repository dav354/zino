//! Run native commands: the fixed queries with bounded time and output, and writes to completion.
//!
//! Failures stay distinct from empty results (ADR 0012).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, Metadata};
use std::future::Future;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, UNIX_EPOCH};

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{DumpableBehavior, Pid, Resource, Rlimit, Signal};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use zino_core::acl::{self, Acl, Permissions};
use zino_core::change::Owner;
use zino_core::dataset::mounted;
use zino_core::native::{NativeText, Wrote};
use zino_core::parameter::{self, ModuleFiles, Value};
use zino_core::query::{self, JOURNAL_FIELDS, Query, Run, Runner};
use zino_core::schedule::timer::{self, Own};
use zino_core::schedule::{self, selftest, snapshots};
use zino_core::share::{self, Files, NfsClient, NfsServer, NfsSettings, Servers};
use zino_core::upgrade;
use zino_core::zpool::ReadError;

use crate::metrics::Device;
use crate::own::TimerFiles;

pub const TIMEOUT: Duration = Duration::from_secs(10);
pub const MAX_OUTPUT: usize = 4 << 20;
const SMARTCTL: &str = "/usr/sbin/smartctl";
/// `journalctl` fails with this if no unit has ever matched the pattern after `-u`.
const NO_UNIT_YET: &[u8] = b"Failed to add filter for units: No data available\n";
/// Read by the helper before a large record size; not a [`Query`].
const MAX_RECORDSIZE: &str = "/sys/module/zfs/parameters/zfs_max_recordsize";

/// The real user and group ID of this process.
pub fn ids() -> (u32, u32) {
    let (uid, gid) = (rustix::process::getuid(), rustix::process::getgid());
    (uid.as_raw(), gid.as_raw())
}

/// The user ID whose rights this process has, which `setuid` programs change.
pub fn effective_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// What runs here, as far as the files of the system say it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct About {
    /// Such as `Debian GNU/Linux 13 (trixie)`.
    pub system: Option<String>,
    pub kernel: Option<String>,
    /// Seconds since the start.
    pub up: Option<u64>,
}

impl About {
    /// These files are small and in memory or on the system disk.
    pub fn read() -> Self {
        let text = |path| std::fs::read_to_string(path).ok();
        Self::parse(
            text("/etc/os-release"),
            text("/proc/sys/kernel/osrelease"),
            text("/proc/uptime"),
        )
    }

    fn parse(release: Option<String>, kernel: Option<String>, uptime: Option<String>) -> Self {
        let system = release.and_then(|text| {
            let name = text.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="))?;
            Some(name.trim_matches(['"', '\'']).to_owned())
        });
        Self {
            system,
            kernel: kernel.map(|text| text.trim().to_owned()),
            up: uptime.and_then(|text| text.split('.').next()?.parse().ok()),
        }
    }
}

/// The name that the host gives itself.
pub fn name() -> Option<String> {
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").ok()?;
    Some(name.trim().to_owned())
}

fn mounted_at_root(mounts: &str) -> Option<String> {
    let (source, kind) = mounted(mounts, "/")?;
    // Of the characters that the kernel escapes, a dataset name can only have the space.
    (kind == "zfs").then(|| source.replace("\\040", " "))
}

/// A crash must not write a password or passphrase to disk.
pub fn keep_out_of_core_dumps() {
    let none = Rlimit {
        current: Some(0),
        maximum: Some(0),
    };
    // Lowering a limit is always allowed.
    let _ = rustix::process::setrlimit(Resource::Core, none);
    // The limit does not hold for a program in `core_pattern`, such as systemd-coredump.
    let _ = rustix::process::set_dumpable_behavior(DumpableBehavior::NotDumpable);
}

/// Runs the verified CLI queries as the current, unprivileged user (ADR 0004).
pub struct OpenZfs;

impl Runner for OpenZfs {
    async fn run(&self, query: Query) -> Run {
        run(
            Path::new(query.program()),
            &query.args(),
            MAX_OUTPUT,
            TIMEOUT,
        )
        .await
    }

    fn servers(&self) -> Servers {
        let there = |program| Path::new(program).exists();
        Servers {
            smb: there(query::SMBD),
            nfs: there(query::EXPORTFS),
        }
    }

    fn max_recordsize(&self) -> Option<u64> {
        // A sysfs read does not block.
        let text = std::fs::read_to_string(MAX_RECORDSIZE).ok()?;
        text.strip_suffix('\n')?.parse().ok()
    }

    fn root_dataset(&self) -> Option<String> {
        // Procfs does not block.
        mounted_at_root(&std::fs::read_to_string("/proc/self/mounts").ok()?)
    }

    async fn share_files(&self) -> Files {
        let read = tokio::task::spawn_blocking(|| Files {
            exports: with_drop_ins(
                Path::new(share::EXPORTS),
                Path::new(share::EXPORTS_DIR),
                "exports",
            ),
            active: text(Path::new(share::ACTIVE_EXPORTS)),
            own_shares: text(Path::new(share::OWN_SHARES)),
            smbd_runs: Path::new(share::SMBD_PID).exists(),
            avahi_runs: Path::new(share::AVAHI_PID).exists(),
            nfsd_runs: text(Path::new(share::NFSD)).is_ok_and(|text| share::nfsd_runs(&text)),
            nfs_conf: with_drop_ins(
                Path::new(share::NFS_CONF),
                Path::new(share::NFS_CONF_DIR),
                "conf",
            ),
        });
        read.await.unwrap_or_default()
    }

    async fn schedule_files(&self) -> schedule::Files {
        let read = tokio::task::spawn_blocking(|| {
            let there = schedule::paths().filter(|path| Path::new(path).exists());
            there.map(|path| (path, text(Path::new(path)))).collect()
        });
        read.await.unwrap_or_default()
    }

    async fn self_tests(&self, paths: Vec<String>) -> selftest::Host {
        let read = tokio::task::spawn_blocking(move || self_tests(paths));
        read.await.unwrap_or_else(|_| selftest::Host::unread())
    }

    async fn snapshots(&self) -> snapshots::Host {
        let read = tokio::task::spawn_blocking(|| {
            let config = present_file(Path::new(snapshots::CONFIG));
            let units = snapshots::UNITS.iter().filter_map(there);
            snapshots::Host {
                sanoid: Path::new(query::SANOID).exists(),
                config: config.transpose(),
                changed: written(Path::new(snapshots::CONFIG)),
                units: units.collect(),
            }
        });
        read.await.unwrap_or_else(|_| snapshots::Host::unread())
    }

    async fn timer_used(&self, timer: String) -> Result<Option<u64>, ReadError> {
        let read = tokio::task::spawn_blocking(move || {
            let stamp = Path::new("/var/lib/systemd/timers").join(format!("stamp-{timer}"));
            match std::fs::metadata(stamp) {
                Ok(found) => Ok(u64::try_from(found.mtime()).ok()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(unreadable(error)),
            }
        });
        read.await.unwrap_or(Err(ReadError::Unavailable))
    }

    async fn timer_file(&self, timer: String) -> Result<Own, ReadError> {
        let read = tokio::task::spawn_blocking(move || {
            let files = TimerFiles::open(Path::new(timer::DIRECTORY), 0);
            files.and_then(|files| files.read(&timer))
        });
        let read = read.await.map_err(|_| ReadError::Unavailable)?;
        read.map_err(unreadable)
    }

    async fn module_files(&self) -> ModuleFiles {
        let read = tokio::task::spawn_blocking(|| ModuleFiles {
            values: parameters(Path::new(parameter::DIRECTORY)),
            configuration: configuration(&parameter::CONFIGURATION.map(Path::new)),
            command_line: present(Path::new(parameter::COMMAND_LINE)),
            arc: present(Path::new(parameter::ARC)),
            mounts: present(Path::new(parameter::MOUNTS)),
        });
        read.await.unwrap_or_default()
    }

    async fn features(&self) -> upgrade::Host {
        let read = tokio::task::spawn_blocking(|| upgrade::Host {
            about: about_features(Path::new(upgrade::FEATURES)),
            own: lists(Path::new(upgrade::OWN_LISTS)),
            shipped: lists(Path::new(upgrade::SHIPPED_LISTS)),
            mounts: present(Path::new(parameter::MOUNTS)),
        });
        read.await.unwrap_or_default()
    }

    async fn permissions(&self, path: String) -> Result<Permissions, ReadError> {
        let read = tokio::task::spawn_blocking(move || {
            let attribute =
                |name: &str, bytes: &mut [u8]| rustix::fs::lgetxattr(&path, name, bytes);
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if !meta.is_dir() => Err(ReadError::Unavailable),
                meta => permissions(meta, attribute),
            }
        });
        let read = read.await;
        read.unwrap_or(Err(ReadError::Unavailable))
    }
}

pub fn owner(meta: &Metadata) -> Owner {
    Owner {
        uid: meta.uid(),
        gid: meta.gid(),
        mode: meta.mode() & 0o7777,
    }
}

/// Who may use a file or directory. An ACL that Zino cannot read is an error, not a missing one.
pub fn permissions(
    meta: io::Result<Metadata>,
    attribute: impl Fn(&str, &mut [u8]) -> rustix::io::Result<usize>,
) -> Result<Permissions, ReadError> {
    let meta = meta.map_err(unreadable)?;
    let owner = owner(&meta);
    // The kernel allows no attribute to be larger.
    let mut bytes = vec![0; 1 << 16];
    let mut read = |name| match attribute(name, &mut bytes) {
        Ok(length) => {
            let decoded = Acl::decode(&bytes[..length]);
            decoded.map(Some).ok_or(ReadError::InvalidOutput)
        }
        Err(Errno::NODATA | Errno::OPNOTSUPP) => Ok(None),
        Err(error) => Err(unreadable(error.into())),
    };
    let acl = match read(acl::ACCESS)? {
        Some((mode, _)) if mode != owner.mode & 0o777 => return Err(ReadError::InvalidOutput),
        found => found.map(|(_, acl)| acl),
    };
    Ok(Permissions {
        owner,
        acl,
        inherited: read(acl::DEFAULT)?,
    })
}

/// A text file of limited size; a missing one is empty.
fn text(path: &Path) -> Result<String, ReadError> {
    let mut text = String::new();
    let read = File::open(path).and_then(|file| {
        io::Read::read_to_string(&mut io::Read::take(file, MAX_OUTPUT as u64 + 1), &mut text)
    });
    match read {
        Ok(length) if length > MAX_OUTPUT => Err(ReadError::Truncated),
        Ok(_) => Ok(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(text),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Err(ReadError::Denied),
        Err(_) => Err(ReadError::InvalidOutput),
    }
}

/// Like [`text`], but a missing file is an error.
fn present(path: &Path) -> Result<String, ReadError> {
    match path.exists() {
        true => text(path),
        false => Err(ReadError::Unavailable),
    }
}

/// What the module says about each feature, by the name that `zpool` uses.
fn about_features(dir: &Path) -> Result<BTreeMap<String, upgrade::About>, ReadError> {
    let mut about = BTreeMap::new();
    for entry in std::fs::read_dir(dir).map_err(unreadable)? {
        let place = entry.map_err(unreadable)?.path();
        let field = |name| present(&place.join(name)).map(|text| text.trim().to_owned());
        let known = upgrade::About {
            text: field("description")?,
            at_once: field("activate_on_enable")? == "1",
        };
        about.insert(field("uname")?, known);
    }
    Ok(about)
}

/// The compatibility files of a directory. One that cannot be read counts as missing, as `zpool`
/// cannot use it either.
fn lists(dir: &Path) -> Result<upgrade::Lists, ReadError> {
    entries(dir, |entry| {
        let path = entry.path();
        let name = entry.file_name().into_string().ok()?;
        let text = path.is_file().then(|| present(&path))?.ok()?;
        Some((name, text))
    })
}

/// Every parameter of a module from its directory in `/sys`.
fn parameters(dir: &Path) -> Result<Vec<Value>, ReadError> {
    let mut values = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(unreadable)? {
        let entry = entry.map_err(unreadable)?;
        let mode = entry.metadata().map_err(unreadable)?.mode();
        values.push(Value {
            name: entry.file_name().to_string_lossy().into_owned(),
            text: text(&entry.path()).ok(),
            changeable: mode & 0o200 != 0,
        });
    }
    Ok(values)
}

/// The files of `modprobe` in these directories that count, in its order.
fn configuration(dirs: &[&Path]) -> Result<Vec<(String, String)>, ReadError> {
    let mut paths = Vec::new();
    for dir in dirs {
        let entries = match std::fs::read_dir(dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            entries => entries.map_err(unreadable)?,
        };
        for entry in entries {
            paths.push(entry.map_err(unreadable)?.path());
        }
    }
    let files = parameter::in_order(paths).into_iter();
    files
        .map(|path| Ok((path.to_string_lossy().into_owned(), text(&path)?)))
        .collect()
}

fn unreadable(error: io::Error) -> ReadError {
    match error.kind() {
        io::ErrorKind::PermissionDenied => ReadError::Denied,
        _ => ReadError::Unavailable,
    }
}

/// The running NFS server from `dir`, which is `/proc/fs/nfsd` and for root only.
pub fn nfs_server(dir: &Path) -> Result<NfsServer, ReadError> {
    let settings =
        NfsSettings::running(&text(&dir.join("versions"))?, &text(&dir.join("threads"))?);
    let settings = settings.ok_or(ReadError::InvalidOutput)?;
    let mut clients = BTreeSet::new();
    for entry in std::fs::read_dir(dir.join("clients")).map_err(unreadable)? {
        // One that leaves meanwhile has no file any more, which reads as empty.
        let info = text(&entry.map_err(unreadable)?.path().join("info"));
        clients.extend(info.ok().as_deref().and_then(NfsClient::parse));
        if clients.len() > share::MAX_CLIENTS {
            break;
        }
    }
    let more = clients.len() > share::MAX_CLIENTS;
    if more {
        clients.pop_last();
    }
    Ok(NfsServer {
        settings,
        clients,
        more,
    })
}

/// `main`, then the files in `dir` that end in `extension`, in the order in which `exportfs` and
/// the NFS server read them.
fn with_drop_ins(
    main: &Path,
    dir: &Path,
    extension: &str,
) -> Result<Vec<(String, String)>, ReadError> {
    let mut paths = vec![main.to_owned()];
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries {
                let path = entry.map_err(|_| ReadError::InvalidOutput)?.path();
                let hidden = path
                    .file_name()
                    .is_some_and(|name| name.as_encoded_bytes()[0] == b'.');
                if !hidden && path.extension().is_some_and(|end| end == extension) {
                    paths.push(path);
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            return Err(ReadError::Denied);
        }
        Err(_) => return Err(ReadError::InvalidOutput),
    }
    paths[1..].sort();
    let files = paths.into_iter();
    files
        .map(|path| Ok((path.to_string_lossy().into_owned(), text(&path)?)))
        .collect()
}

pub(crate) fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("LC_ALL", "C")
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .kill_on_drop(true);
    command
}

/// What a native write reads besides its arguments. Every command has to say so, because the
/// error text of one that reads a secret goes nowhere (ADR 0058). No `Debug`, which would print it.
pub enum Secret<'a, T: ?Sized> {
    /// It reads none.
    Nothing,
    /// This one, from its standard input.
    Given(&'a T),
    /// One that it opens itself, such as a key file.
    InFile,
}

impl<'a, T: ?Sized> Secret<'a, T> {
    pub fn given(&self) -> Option<&'a T> {
        match self {
            Self::Given(secret) => Some(secret),
            Self::Nothing | Self::InFile => None,
        }
    }

    pub fn map<U: ?Sized>(self, with: impl FnOnce(&'a T) -> &'a U) -> Secret<'a, U> {
        match self {
            Self::Nothing => Secret::Nothing,
            Self::Given(secret) => Secret::Given(with(secret)),
            Self::InFile => Secret::InFile,
        }
    }
}

/// A native write.
pub struct Native<'a> {
    pub program: &'a Path,
    pub args: Vec<String>,
    pub secret: Secret<'a, [u8]>,
    /// Where its error text is kept, in a file without a name.
    pub runtime: &'a Path,
    /// The lock that it holds until it exits (ADR 0030).
    pub lock: BorrowedFd<'a>,
}

/// The error text of a command that may outlive the helper. The kernel removes the file with
/// its last holder.
struct ErrorText(Option<File>);

impl ErrorText {
    fn new(native: &Native<'_>) -> Self {
        let Secret::Nothing = native.secret else {
            return Self(None);
        };
        // `EXCL` keeps the file from ever getting a name.
        let flags = OFlags::TMPFILE | OFlags::EXCL | OFlags::RDWR | OFlags::CLOEXEC;
        let mode = Mode::RUSR | Mode::WUSR;
        // The change matters more than the text, for example if `/run` is full.
        let file = rustix::fs::open(native.runtime, flags, mode).ok();
        Self(file.map(File::from))
    }

    fn sink(&self) -> io::Result<Stdio> {
        match &self.0 {
            Some(file) => file.try_clone().map(Stdio::from),
            None => Ok(Stdio::null()),
        }
    }

    fn read(&self) -> Option<NativeText> {
        let file = self.0.as_ref()?;
        let size = file.metadata().ok()?.len();
        let start = size.saturating_sub(NativeText::MAX_BYTES as u64);
        let mut end = vec![0; (size - start) as usize];
        file.read_exact_at(&mut end, start).ok()?;
        NativeText::read(&end, start > 0)
    }
}

/// A command that nothing stops by accident: dropping the caller does not kill it, its own
/// process group keeps Ctrl-C in the helper's terminal away from it, and without output
/// pipes losing the helper cannot end it either. It holds the lock as its standard input until
/// it exits.
fn lasting(native: &Native<'_>) -> io::Result<(Command, ErrorText)> {
    let errors = ErrorText::new(native);
    let mut command = command(native.program);
    command
        .args(&native.args)
        .kill_on_drop(false)
        .process_group(0)
        .stdin(native.lock.try_clone_to_owned()?)
        .stdout(Stdio::null())
        .stderr(errors.sink()?);
    Ok((command, errors))
}

/// How a long command on files ended.
pub struct Ended {
    /// `None` after a signal.
    pub code: Option<i32>,
    /// Whether it printed anything, if that was asked for.
    pub output: bool,
    /// What it said if it failed.
    pub errors: Option<NativeText>,
}

/// Run a command on the files below `dir`, its working directory, for as long as it takes.
/// `stop` ends it early. Only a comparison has its output read, so losing the
/// helper can end nothing that matters.
pub async fn on_files(
    native: Native<'_>,
    dir: &File,
    listen: bool,
    stop: impl Future<Output = ()>,
) -> io::Result<Ended> {
    let (mut command, errors) = lasting(&native)?;
    command.current_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    if listen {
        command.stdout(Stdio::piped());
    }
    let mut child = command.spawn()?;
    let stdout = child.stdout.take();
    let ended = async {
        let output = match stdout {
            // The rest does not matter; closing the pipe ends the command.
            Some(mut stdout) => stdout.read(&mut [0]).await? > 0,
            None => false,
        };
        let code = child.wait().await?.code();
        let errors = (code != Some(0)).then(|| errors.read()).flatten();
        Ok(Ended {
            code,
            output,
            errors,
        })
    };
    tokio::select! {
        ended = ended => return ended,
        () = stop => {}
    }
    // SIGTERM lets rsync end its own processes too, unlike the SIGKILL of `Child::kill`.
    // Nothing has waited for the child yet, so the ID is still its own.
    if let Some(pid) = child.id().and_then(|pid| Pid::from_raw(pid as i32)) {
        let _ = rustix::process::kill_process(pid, Signal::TERM);
    }
    let code = child.wait().await?.code();
    Ok(Ended {
        code,
        output: false,
        errors: None,
    })
}

/// Run a native write to completion. There is no timeout (ADR 0030).
pub async fn write(native: Native<'_>) -> Wrote {
    let (mut command, errors) = lasting(&native).map_err(|_| None)?;
    let secret = native.secret.given();
    if secret.is_some() {
        let held = native.lock.try_clone_to_owned().map_err(|_| None)?;
        // What little these commands print ends up in the lock file.
        command.stdin(Stdio::piped()).stdout(held);
    }
    let mut child = command.spawn().map_err(|_| None)?;
    let sent = match (secret, child.stdin.take()) {
        (None, _) => true,
        (Some(secret), Some(mut stdin)) => {
            stdin.write_all(secret).await.is_ok() && stdin.write_all(b"\n").await.is_ok()
        }
        (Some(_), None) => false,
    };
    match child.wait().await.is_ok_and(|status| status.success()) && sent {
        true => Ok(()),
        false => Err(errors.read()),
    }
}

fn spawn_error(error: &io::Error) -> ReadError {
    match error.kind() {
        io::ErrorKind::NotFound => ReadError::Unavailable,
        io::ErrorKind::PermissionDenied => ReadError::Denied,
        _ => ReadError::CommandFailed,
    }
}

/// A file that Zino may have written, if it is there. Blocking.
fn present_file(path: &Path) -> Option<Result<String, ReadError>> {
    match std::fs::symlink_metadata(path) {
        Ok(found) if found.is_file() => Some(text(path)),
        // Somebody's link or directory. Zino writes neither, so it counts as changed.
        Ok(_) => Some(Ok(String::new())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => Some(Err(unreadable(error))),
    }
}

/// When a file was written, in seconds.
fn written(path: &Path) -> Option<u64> {
    let at = std::fs::metadata(path)
        .and_then(|found| found.modified())
        .ok()?;
    Some(at.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

fn there(unit: &selftest::UnitFile) -> Option<(&'static str, Result<String, ReadError>)> {
    Some((unit.name, present_file(Path::new(unit.path))?))
}

/// Blocking.
fn self_tests(paths: Vec<String>) -> selftest::Host {
    let node = |path: String| Some((path.clone(), Device::find(&path)?.name));
    selftest::Host {
        units: selftest::UNITS.iter().flatten().filter_map(there).collect(),
        enabled: entries(Path::new(selftest::ENABLED), |entry| {
            let name = entry.file_name().into_string().ok()?;
            (name.starts_with(selftest::PREFIX) && name.ends_with(".timer")).then_some(name)
        }),
        own: match TimerFiles::open(Path::new(timer::DIRECTORY), 0) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            files => files
                .and_then(|files| files.all(selftest::PREFIX))
                .map_err(unreadable),
        },
        names: entries(Path::new(selftest::DISKS), |entry| {
            let name = entry.file_name().into_string().ok()?;
            let node = std::fs::canonicalize(entry.path()).ok()?;
            let disk = Device::find(node.to_str()?)?;
            // Not a partition.
            (disk.node() == node.to_str()?).then_some((name, disk.name))
        }),
        nodes: paths.into_iter().filter_map(node).collect(),
        smartctl: Path::new(SMARTCTL).exists(),
    }
}

/// What `read` finds in a directory; nothing if it does not exist.
fn entries<T, All: FromIterator<T>>(
    directory: &Path,
    read: impl Fn(std::fs::DirEntry) -> Option<T>,
) -> Result<All, ReadError> {
    let all = match std::fs::read_dir(directory) {
        Ok(all) => all,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(std::iter::empty().collect());
        }
        Err(error) => return Err(unreadable(error)),
    };
    let found = all.map(|entry| Ok(read(entry?)));
    let found: io::Result<Vec<Option<T>>> = found.collect();
    Ok(found.map_err(unreadable)?.into_iter().flatten().collect())
}

/// `smartctl` for one disk. Its exit status describes the disk, so every status is an answer.
pub async fn smart(node: &str) -> Run {
    let args = zino_core::smart::args(node);
    run_if(Path::new(SMARTCTL), &args, MAX_OUTPUT, TIMEOUT, |_| true).await
}

/// Run a fixed program without a shell, inherited environment or stdin.
pub async fn run(program: &Path, args: &[&str], limit: usize, timeout: Duration) -> Run {
    run_if(program, args, limit, timeout, |code| code == 0).await
}

async fn run_if(
    program: &Path,
    args: &[&str],
    limit: usize,
    timeout: Duration,
    accept: fn(i32) -> bool,
) -> Run {
    let spawned = command(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => return Run::Error(spawn_error(&error)),
    };
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let work = async {
        // Read both pipes together; a full stderr pipe must not stall stdout.
        let (out, err) = tokio::join!(read(stdout, limit), read(stderr, limit));
        (out, err, child.wait().await)
    };
    // On timeout the child is dropped and killed.
    let Ok((out, err, status)) = tokio::time::timeout(timeout, work).await else {
        return Run::Error(ReadError::TimedOut);
    };
    match (out, err, status) {
        (Read::TooLong, _, _) | (_, Read::TooLong, _) => Run::Error(ReadError::Truncated),
        (_, Read::Done(stderr), Ok(_))
            if args.contains(&JOURNAL_FIELDS)
                && stderr.split(|b| *b == b'\n').any(|line| {
                    line.starts_with(b"Hint: You are currently not seeing messages")
                        || line.starts_with(
                            b"No journal files were opened due to insufficient permissions",
                        )
                }) =>
        {
            Run::Error(ReadError::Denied)
        }
        // A damaged journal adds lines of its own and stays an error.
        (Read::Done(stdout), Read::Done(stderr), Ok(status))
            if status.code() == Some(1)
                && stdout.is_empty()
                && args.contains(&JOURNAL_FIELDS)
                && stderr == NO_UNIT_YET =>
        {
            Run::Success {
                stdout,
                stderr: Vec::new(),
            }
        }
        (Read::Done(stdout), Read::Done(stderr), Ok(status))
            if status.code().is_some_and(accept) =>
        {
            Run::Success { stdout, stderr }
        }
        (Read::Done(_), Read::Done(stderr), Ok(status)) if status.code().is_some() => {
            Run::Error(failure(args, &stderr))
        }
        _ => Run::Error(ReadError::CommandFailed),
    }
}

// Only recognize explicit C-locale diagnostics. Never propagate the raw text.
fn failure(args: &[&str], stderr: &[u8]) -> ReadError {
    match stderr.split(|&byte| byte == b'\n').next() {
        Some(b"Permission denied the ZFS utilities must be run as root.")
        | Some(b"No journal files were opened due to insufficient permissions.") => {
            ReadError::Denied
        }
        Some(b"invalid option -- 'j'")
            if args.iter().any(|arg| matches!(*arg, "-j" | "-jp" | "-jpt")) =>
        {
            ReadError::UnsupportedOption
        }
        Some(line) if line.starts_with(b"bad property list: invalid property") => {
            ReadError::UnsupportedOption
        }
        _ => ReadError::CommandFailed,
    }
}

enum Read {
    Done(Vec<u8>),
    TooLong,
    Error,
}

/// Dropping the pipe early makes a chatty child fail with EPIPE instead of blocking.
async fn read(pipe: Option<impl AsyncRead + Unpin>, limit: usize) -> Read {
    let Some(pipe) = pipe else {
        return Read::Error;
    };
    let mut buf = Vec::new();
    match pipe.take(limit as u64 + 1).read_to_end(&mut buf).await {
        Ok(_) if buf.len() > limit => Read::TooLong,
        Ok(_) => Read::Done(buf),
        Err(_) => Read::Error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::Permissions;
    use std::os::fd::AsFd;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_crash_leaves_no_memory_behind() {
        keep_out_of_core_dumps();
        assert_eq!(
            rustix::process::getrlimit(Resource::Core).maximum,
            Some(0),
            "for a file"
        );
        let dumpable = rustix::process::dumpable_behavior().unwrap();
        assert_eq!(dumpable, DumpableBehavior::NotDumpable, "for a program");
        // The kernel gives these files to root now, but the process may still follow its own.
        let here = File::open("/").unwrap();
        let path = format!("/proc/self/fd/{}", here.as_raw_fd());
        assert!(std::fs::read_dir(path).is_ok());
        assert!(std::fs::read_to_string("/proc/self/mounts").is_ok());
    }

    #[test]
    fn the_dataset_at_the_root_is_found_whatever_its_mountpoint_says() {
        let system = "rpool/ROOT/my\\040system / zfs rw,relatime,xattr,posixacl 0 0\n";
        let others = "tank /tank zfs rw 0 0\nproc /proc proc rw 0 0\n";
        let found = |mounts: &[&str]| mounted_at_root(&mounts.concat());
        let system_found = found(&["rootfs / rootfs rw 0 0\n", system, others]);
        assert_eq!(system_found.as_deref(), Some("rpool/ROOT/my system"));
        assert_eq!(found(&[system, "overlay / overlay rw 0 0\n"]), None);
        assert_eq!(found(&[others]), None);
    }

    #[test]
    fn features_and_compatibility_files_are_read_from_their_directories() {
        let dir = std::env::temp_dir().join(format!("zino-features-{}", std::process::id()));
        let feature = dir.join("module/com.delphix:head_errlog");
        std::fs::create_dir_all(&feature).unwrap();
        for (name, text) in [
            ("uname", "head_errlog\n"),
            (
                "description",
                "Support for per-dataset on-disk error logs.\n",
            ),
            ("activate_on_enable", "1\n"),
        ] {
            std::fs::write(feature.join(name), text).unwrap();
        }
        let about = about_features(&dir.join("module")).unwrap();
        let known = &about["head_errlog"];
        assert_eq!(known.text, "Support for per-dataset on-disk error logs.");
        assert!(known.at_once);
        std::fs::remove_file(feature.join("uname")).unwrap();
        assert!(about_features(&dir.join("module")).is_err());
        assert!(about_features(&dir.join("gone")).is_err());

        let files = dir.join("lists");
        std::fs::create_dir_all(files.join("directory")).unwrap();
        std::fs::write(files.join("openzfs-2.1-linux"), "lz4_compress\n").unwrap();
        // OpenZFS links several names to one file.
        std::os::unix::fs::symlink("openzfs-2.1-linux", files.join("2021")).unwrap();
        std::os::unix::fs::symlink("nowhere", files.join("broken")).unwrap();
        let found = lists(&files).unwrap();
        let names: Vec<_> = found.keys().map(String::as_str).collect();
        assert_eq!(names, ["2021", "openzfs-2.1-linux"]);
        assert_eq!(found["2021"], "lz4_compress\n");
        assert_eq!(lists(&dir.join("gone")), Ok(upgrade::Lists::new()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_running_host_names_its_kernel_and_the_time_since_its_start() {
        let host = About::read();
        assert!(host.kernel.is_some_and(|kernel| !kernel.is_empty()));
        assert!(host.up.is_some());
    }

    #[tokio::test]
    async fn a_stop_lets_the_command_end_itself() {
        let dir = std::fs::File::open("/").unwrap();
        let script = "trap 'exit 7' TERM; while :; do :; done";
        let stop = tokio::time::sleep(Duration::from_millis(200));
        let native = Native {
            program: Path::new("/bin/sh"),
            args: vec!["-c".into(), script.into()],
            secret: Secret::Nothing,
            runtime: &std::env::temp_dir(),
            lock: dir.as_fd(),
        };
        let ended = on_files(native, &dir, true, stop).await;
        assert_eq!(ended.unwrap().code, Some(7));
    }

    #[test]
    fn the_host_says_only_what_its_files_say() {
        let text = |text: &str| Some(text.to_owned());
        let release =
            "ID=debian\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nVERSION_ID=\"13\"\n";
        assert_eq!(
            About::parse(
                text(release),
                text("6.12.57+deb13\n"),
                text("3542405.31 1.2\n")
            ),
            About {
                system: text("Debian GNU/Linux 13 (trixie)"),
                kernel: text("6.12.57+deb13"),
                up: Some(3_542_405),
            }
        );
        assert_eq!(
            About::parse(text("ID=x\n"), None, text("soon")),
            About::default()
        );
    }

    #[test]
    fn a_client_that_leaves_meanwhile_is_left_out() {
        let dir = std::env::temp_dir().join(format!("zino-nfsd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(nfs_server(&dir), Err(ReadError::InvalidOutput));
        let clients = dir.join("clients");
        std::fs::create_dir_all(&clients).unwrap();
        std::fs::write(dir.join("threads"), "16\n").unwrap();
        std::fs::write(dir.join("versions"), "-3 +4 +4.1 +4.2\n").unwrap();
        std::fs::create_dir(clients.join("gone")).unwrap();
        let connect = |id: usize| {
            let at = clients.join(id.to_string());
            std::fs::create_dir(&at).unwrap();
            let [high, low] = (id as u16).to_be_bytes();
            let info = format!("address: \"10.0.{high}.{low}:7\"\nminor version: 2\n");
            std::fs::write(at.join("info"), info).unwrap();
        };
        // Root reads it anyway.
        if !rustix::process::geteuid().is_root() {
            let allow = |mode| {
                std::fs::set_permissions(&clients, Permissions::from_mode(mode)).unwrap();
            };
            allow(0);
            assert_eq!(nfs_server(&dir), Err(ReadError::Denied));
            allow(0o700);
        }
        connect(1);
        let server = nfs_server(&dir).unwrap();
        assert_eq!((server.settings.threads, server.more), (16, false));
        assert_eq!(server.settings.versions.len(), 3);
        assert_eq!(server.clients.len(), 1);
        (2..=share::MAX_CLIENTS).for_each(connect);
        assert!(!nfs_server(&dir).unwrap().more);
        connect(share::MAX_CLIENTS + 1);
        let server = nfs_server(&dir).unwrap();
        assert_eq!(
            (server.clients.len(), server.more),
            (share::MAX_CLIENTS, true)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn exports_come_from_the_files_that_exportfs_reads() {
        let dir = std::env::temp_dir().join(format!("zino-exports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let main = dir.join("exports");
        for name in [
            "b.exports",
            "a.exports",
            ".hidden.exports",
            "a.exports.bak",
            "exports",
        ] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        let read = with_drop_ins(&main, &dir, "exports").unwrap();
        let read: Vec<_> = read.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(read, ["exports", "a.exports", "b.exports"]);
        std::fs::remove_dir_all(&dir).unwrap();
        // Neither is there until someone writes one.
        assert_eq!(with_drop_ins(&main, &dir, "exports").unwrap()[0].1, "");
    }

    #[test]
    fn modprobe_files_count_by_name_and_hide_each_other() {
        let dir = std::env::temp_dir().join(format!("zino-modprobe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let [first, second] = ["first", "second"].map(|name| dir.join(name));
        for (at, names) in [
            (
                &first,
                ["b.conf", "zfs.conf", "zfs.conf.bak", ".x.conf"].as_slice(),
            ),
            (&second, &["a.conf", "zfs.conf", "zz.conf"]),
        ] {
            std::fs::create_dir_all(at).unwrap();
            for name in names {
                std::fs::write(at.join(name), "").unwrap();
            }
        }
        let found = configuration(&[&first, &dir.join("none"), &second]).unwrap();
        let paths = [
            "second/a.conf",
            "first/b.conf",
            "first/zfs.conf",
            "second/zz.conf",
        ];
        let paths = paths.map(|path| dir.join(path).to_string_lossy().into_owned());
        assert_eq!(
            found.into_iter().map(|(path, _)| path).collect::<Vec<_>>(),
            paths
        );

        std::fs::set_permissions(first.join("b.conf"), Permissions::from_mode(0o444)).unwrap();
        let mut found = parameters(&first).unwrap();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(
            (found[1].name.as_str(), found[1].changeable),
            ("b.conf", false)
        );
        assert!(found[2].changeable);
        assert_eq!(parameters(&dir.join("none")), Err(ReadError::Unavailable));
        assert_eq!(present(&dir.join("none")), Err(ReadError::Unavailable));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn unreadable_places_are_told_apart() {
        let dir = std::env::temp_dir().join(format!("zino-places-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mode = |path: &Path, mode| {
            std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
        };
        let (file, closed) = (dir.join("file"), dir.join("closed"));
        std::fs::create_dir_all(closed.join("inner")).unwrap();
        let size = |size| std::fs::write(&file, "x".repeat(size)).unwrap();
        size(MAX_OUTPUT);
        assert_eq!(text(&file).map(|text| text.len()), Ok(MAX_OUTPUT));
        size(MAX_OUTPUT + 1);
        assert_eq!(text(&file), Err(ReadError::Truncated));
        assert_eq!(text(&dir), Err(ReadError::InvalidOutput));
        assert_eq!(
            with_drop_ins(&dir.join("none"), &file, "exports"),
            Err(ReadError::InvalidOutput)
        );

        let read = |path: &Path| OpenZfs.permissions(path.to_string_lossy().into_owned());
        let owner = async |path: &Path| read(path).await.map(|found| found.owner);
        mode(&dir, 0o1750);
        assert_eq!(owner(&dir).await.unwrap().mode, 0o1750);
        for path in [&file, &dir.join("none")] {
            assert_eq!(owner(path).await, Err(ReadError::Unavailable));
        }
        assert_eq!(read(&dir).await.unwrap().acl, None);
        let entries = Acl {
            mask: Some(7),
            users: [(4711, 7)].into(),
            ..Acl::default()
        };
        let flags = rustix::fs::XattrFlags::empty();
        match rustix::fs::setxattr(&dir, acl::ACCESS, &entries.encode(0o770), flags) {
            Err(Errno::OPNOTSUPP) => {}
            result => {
                result.unwrap();
                let found = read(&dir).await.unwrap();
                assert_eq!((found.owner.mode, found.inherited), (0o1770, None));
                assert_eq!(found.acl.as_ref(), Some(&entries));
                // The mode and the ACL come from two moments.
                let other = |name: &str, bytes: &mut [u8]| {
                    if name == acl::DEFAULT {
                        return Err(Errno::NODATA);
                    }
                    let text = entries.encode(0o470);
                    bytes[..text.len()].copy_from_slice(&text);
                    Ok(text.len())
                };
                let mixed = super::permissions(std::fs::metadata(&dir), other);
                assert_eq!(mixed, Err(ReadError::InvalidOutput));
                rustix::fs::setxattr(&dir, acl::DEFAULT, &entries.encode(0o750), flags).unwrap();
                let found = read(&dir).await.unwrap();
                // The mask takes the group's place in the mode.
                assert_eq!(found.inherited, Some((0o770, entries)));
            }
        }
        // Nothing is closed to root.
        if !rustix::process::geteuid().is_root() {
            mode(&closed, 0);
            assert_eq!(text(&closed.join("file")), Err(ReadError::Denied));
            assert_eq!(
                with_drop_ins(&file, &closed, "exports"),
                Err(ReadError::Denied)
            );
            assert_eq!(owner(&closed.join("inner")).await, Err(ReadError::Denied));
            mode(&closed, 0o700);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
