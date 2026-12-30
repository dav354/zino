//! Linux descriptor-relative file access for the privileged adapter.

use std::ffi::{CStr, c_int};
use std::fs::{File, FileTimes, Metadata, Permissions};
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
use std::time::Instant;

use rustix::fs::{Access, AtFlags, CWD, Mode, OFlags, ResolveFlags};
use rustix::io::Errno;
use rustix::process::{Gid, Uid};

use super::{Mounted, Peer, Reason};
use zino_core::change::Passphrase;
use zino_core::dataset::{FileFacts, RestoreInput, RestoreNames, restore::MAX_RESTORE_BYTES};
use zino_system::host;

const DIRECTORY: OFlags = OFlags::PATH.union(OFlags::DIRECTORY);
const INSIDE: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_XDEV);
// Missing from rustix and from libc for Linux: <asm-generic/socket.h>, same on x86_64 and aarch64.
const SO_PEERGROUPS: c_int = 59;

/// The supplementary groups of the process at the other end of `socket`.
pub(super) fn peer_groups(socket: RawFd) -> io::Result<Vec<u32>> {
    let mut groups = vec![0_u32; 64];
    loop {
        let mut len = (groups.len() * size_of::<u32>()) as libc::socklen_t;
        // SAFETY: the buffer is live and `len` states its size in bytes.
        let rc = unsafe {
            libc::getsockopt(
                socket,
                libc::SOL_SOCKET,
                SO_PEERGROUPS,
                groups.as_mut_ptr().cast(),
                &raw mut len,
            )
        };
        let needed = len as usize / size_of::<u32>();
        if rc == 0 {
            groups.truncate(needed);
            return Ok(groups);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ERANGE) || needed <= groups.len() {
            return Err(error);
        }
        groups.resize(needed, 0);
    }
}

/// The supplementary groups of this process.
pub(super) fn own_groups() -> io::Result<Vec<u32>> {
    let groups = rustix::process::getgroups()?;
    Ok(groups.into_iter().map(Gid::as_raw).collect())
}

/// Do `work` as `peer`, in a thread that ends with it.
///
/// The thread takes the peer's groups and effective IDs, which the file-system IDs follow. rustix
/// changes only the calling thread, unlike the C library. Leaving UID 0 drops its capabilities.
/// The real ID stays root's, so the peer cannot signal it.
pub(super) fn as_peer<T: Send>(
    peer: &Peer,
    work: impl FnOnce() -> io::Result<T> + Send,
) -> io::Result<T> {
    let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
    let groups = peer.groups.as_deref().ok_or_else(denied)?;
    let mut wanted = groups.to_vec();
    wanted.sort_unstable();
    // Without root, a process can keep but not change its groups, as in tests.
    let keep_groups = own_groups().is_ok_and(|mut own| {
        own.sort_unstable();
        own == wanted
    });
    let work = || {
        if !keep_groups {
            let groups: Vec<_> = groups.iter().copied().map(Gid::from_raw).collect();
            rustix::thread::set_thread_groups(&groups)?;
        }
        rustix::thread::set_thread_res_gid(None, Gid::from_raw(peer.gid), None)?;
        rustix::thread::set_thread_res_uid(None, Uid::from_raw(peer.uid), None)?;
        // The kernel takes an ID of -1 as "no change", so read them back.
        if rustix::process::getegid().as_raw() != peer.gid
            || rustix::process::geteuid().as_raw() != peer.uid
        {
            return Err(denied());
        }
        work()
    };
    let done = std::thread::scope(|scope| scope.spawn(work).join());
    done.unwrap_or_else(|_| Err(denied()))
}

/// Whether `peer` could reach `path`, which is `dir`, and create a file there itself (ADR 0025).
/// The thread walks the path and asks the kernel; `accessat` cannot fall back to the real ID.
fn may_create(dir: &File, path: &str, peer: &Peer) -> Result<(), Reason> {
    let allowed = as_peer(peer, || {
        // The descriptor came from root, so it says nothing about the directories above.
        let found = open(CWD, path, DIRECTORY, ResolveFlags::NO_SYMLINKS, 0)?;
        if !same_file(&found.metadata()?, &dir.metadata()?) {
            return Ok(false);
        }
        let access = Access::WRITE_OK | Access::EXEC_OK;
        rustix::fs::accessat(dir, ".", access, AtFlags::EACCESS)?;
        Ok(true)
    });
    let allowed = matches!(allowed, Ok(true));
    allowed.then_some(()).ok_or(Reason::TargetNotWritable)
}

fn same_file(a: &Metadata, b: &Metadata) -> bool {
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

fn open(
    dir: impl AsFd,
    name: &str,
    flags: OFlags,
    resolve: ResolveFlags,
    mode: u32,
) -> io::Result<File> {
    let mode = Mode::from_raw_mode(mode);
    let fd = rustix::fs::openat2(dir, name, flags | OFlags::CLOEXEC, mode, resolve)?;
    Ok(fd.into())
}

/// Pin the configured key file without opening its data for reading.
pub(super) fn key_file(path: &str) -> Result<File, Reason> {
    let file = open(CWD, path, OFlags::PATH, ResolveFlags::NO_SYMLINKS, 0)
        .map_err(|_| Reason::UnsafeKeyFile)?;
    let meta = file.metadata().map_err(|_| Reason::UnsafeKeyFile)?;
    (meta.is_file()
        && meta.uid() == 0
        && matches!(meta.mode() & 0o7777, 0o400 | 0o600)
        && (Passphrase::MIN_BYTES as u64..=Passphrase::MAX_BYTES as u64 + 1).contains(&meta.len()))
    .then_some(file)
    .ok_or(Reason::UnsafeKeyFile)
}

fn unescape(raw: &str) -> Option<Vec<u8>> {
    let mut result = Vec::new();
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        let b = if b == b'\\' {
            match (bytes.next()?, bytes.next()?, bytes.next()?) {
                (b'0', b'4', b'0') => b' ',
                (b'0', b'1', b'1') => b'\t',
                (b'0', b'1', b'2') => b'\n',
                (b'1', b'3', b'4') => b'\\',
                _ => return None,
            }
        } else {
            b
        };
        result.push(b);
    }
    Some(result)
}

fn is_zfs_mount(text: &str, id: u64, at: &str, source: &str) -> bool {
    let mut rows = text.lines().filter_map(|line| {
        let (left, right) = line.split_once(" - ")?;
        let mut columns = left.split_ascii_whitespace();
        (columns.next()?.parse::<u64>().ok()? == id).then_some((columns, right))
    });
    let Some((mut fields, right)) = rows.next() else {
        return false;
    };
    let root = fields.nth(2);
    let path = fields.next().and_then(unescape);
    let mut properties = right.split_ascii_whitespace();
    rows.next().is_none()
        && root == Some("/")
        && path.as_deref() == Some(at.as_bytes())
        && properties.next() == Some("zfs")
        && properties.next().and_then(unescape).as_deref() == Some(source.as_bytes())
}

/// The mount `file` lies on, if it is `source` mounted at `at`. Local tests replace it.
type MountCheck = fn(file: &File, at: &str, source: &str) -> Result<u64, Reason>;

/// Require the root of a ZFS mount and return its ID.
fn zfs_mount(file: &File, at: &str, source: &str) -> Result<u64, Reason> {
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))
        .map_err(|_| Reason::UnsafeFile)?;
    let id = info
        .lines()
        .find_map(|line| line.strip_prefix("mnt_id:\t"))
        .and_then(|id| id.parse().ok())
        .ok_or(Reason::UnsafeFile)?;
    is_zfs_mount(&mounts()?, id, at, source)
        .then_some(id)
        .ok_or(Reason::UnsafeFile)
}

fn mounts() -> Result<String, Reason> {
    let file = File::open("/proc/self/mountinfo").map_err(|_| Reason::UnsafeFile)?;
    let mut text = String::new();
    file.take((4 << 20) + 1)
        .read_to_string(&mut text)
        .map_err(|_| Reason::UnsafeFile)?;
    if text.len() > 4 << 20 {
        return Err(Reason::UnsafeFile);
    }
    Ok(text)
}

/// The root directory of a dataset at its mountpoint, reached without symlinks.
pub(super) fn mounted(mounted: &Mounted) -> Result<File, Reason> {
    let dir = open(CWD, &mounted.at, DIRECTORY, ResolveFlags::NO_SYMLINKS, 0)
        .map_err(|_| Reason::UnsafeFile)?;
    zfs_mount(&dir, &mounted.at, &mounted.dataset)?;
    Ok(dir)
}

/// The same directory, opened so that its attributes can be read and changed.
pub(super) fn readable(dir: &File) -> Result<File, Reason> {
    let flags = OFlags::RDONLY.union(OFlags::DIRECTORY);
    open(dir, ".", flags, INSIDE, 0).map_err(|_| Reason::UnsafeFile)
}

/// Whether `path` is missing or an empty directory that only root could put there.
pub(super) fn mountpoint(path: &str) -> Result<(), Reason> {
    let root = open(CWD, "/", DIRECTORY, ResolveFlags::empty(), 0)
        .map_err(|_| Reason::UnsafeMountpoint)?;
    free_below(root, path, 0)
}

/// The same for `path` below `dir`, whose directories must belong to `owner`.
fn free_below(mut dir: File, path: &str, owner: u32) -> Result<(), Reason> {
    let mut names = path.trim_start_matches('/').split('/').peekable();
    while let Some(name) = names.next() {
        let meta = dir.metadata().map_err(|_| Reason::UnsafeMountpoint)?;
        if meta.uid() != owner || meta.mode() & 0o022 != 0 {
            return Err(Reason::UnsafeMountpoint);
        }
        // Only the last one must not be a mount already.
        let resolve = match names.peek() {
            Some(_) => ResolveFlags::NO_SYMLINKS,
            None => INSIDE,
        };
        dir = match open(&dir, name, DIRECTORY, resolve, 0) {
            Ok(next) => next,
            // OpenZFS creates the rest as root.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
                return Err(Reason::MountpointInUse);
            }
            Err(_) => return Err(Reason::UnsafeMountpoint),
        };
    }
    let readable = readable(&dir).map_err(|_| Reason::UnsafeMountpoint)?;
    let entries = rustix::fs::Dir::read_from(&readable).map_err(|_| Reason::UnsafeMountpoint)?;
    for entry in entries {
        let entry = entry.map_err(|_| Reason::UnsafeMountpoint)?;
        if !matches!(entry.file_name().to_bytes(), b"." | b"..") {
            return Err(Reason::MountpointInUse);
        }
    }
    Ok(())
}

/// An entry of a directory itself, whatever it is. A mount there is an error.
pub(super) fn pin(dir: BorrowedFd<'_>, name: &CStr) -> Result<OwnedFd, Errno> {
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    rustix::fs::openat2(dir, name, flags, Mode::empty(), INSIDE)
}

struct Opened {
    source_dir: File,
    dir: File,
    facts: FileFacts,
}

fn live_root(loc: &str) -> Result<File, Reason> {
    if !loc.starts_with('/') {
        return Err(Reason::UnsafeFile);
    }
    open(CWD, loc, DIRECTORY, ResolveFlags::NO_SYMLINKS, 0).map_err(|_| Reason::UnsafeFile)
}

/// Open `name` below `dir`. Only what is surely not there is `missing`.
fn inside(dir: &File, name: &str, flags: OFlags, missing: Reason) -> Result<File, Reason> {
    open(dir, name, flags, INSIDE, 0).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => missing,
        _ => Reason::UnsafeFile,
    })
}

fn live_directory(live: &File, names: &RestoreNames<'_>) -> Result<File, Reason> {
    inside(live, names.directory, DIRECTORY, Reason::DirectoryMissing)
}

fn target_path(loc: &str, names: &RestoreNames<'_>) -> String {
    format!("{}/{}", loc.trim_end_matches('/'), names.directory)
}

fn inspect(
    input: &RestoreInput,
    loc: &str,
    peer: Option<&Peer>,
    mount: MountCheck,
) -> Result<Opened, Reason> {
    let names = input.names().ok_or(Reason::BadRequest)?;
    let live = live_root(loc)?;
    let mounted = format!(".zfs/snapshot/{}", names.snapshot);
    // O_PATH may return the automount trigger instead of entering the snapshot mount.
    let snap_dir = open(
        &live,
        &mounted,
        OFlags::RDONLY | OFlags::DIRECTORY,
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
        0,
    )
    .map_err(|_| Reason::UnsafeFile)?;
    let base_id = mount(&live, loc, names.dataset)?;
    let snap_path = format!("{}/{mounted}", loc.trim_end_matches('/'));
    if mount(&snap_dir, &snap_path, &input.snapshot)? == base_id {
        return Err(Reason::UnsafeFile);
    }

    let missing = Reason::SourceMissing;
    let source_dir = inside(&snap_dir, names.directory, DIRECTORY, missing)?;
    let source = inside(&source_dir, names.source, OFlags::PATH, missing)?;
    let dir = live_directory(&live, &names)?;
    let meta = source.metadata().map_err(|_| Reason::UnsafeFile)?;
    if !meta.is_file() || meta.mode() & 0o6000 != 0 {
        return Err(Reason::UnsafeFile);
    }
    if meta.size() > MAX_RESTORE_BYTES {
        return Err(Reason::FileTooLarge);
    }
    match open(&dir, names.target, OFlags::PATH, INSIDE, 0) {
        Ok(_) => return Err(Reason::DestinationExists),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(_) => return Err(Reason::UnsafeFile),
    }
    if let Some(peer) = peer {
        may_create(&dir, &target_path(loc, &names), peer)?;
    }
    let parent = dir.metadata().map_err(|_| Reason::UnsafeFile)?;
    let facts = facts(&meta, plain_mode(&source)?, &parent);
    Ok(Opened {
        source_dir,
        dir,
        facts,
    })
}

/// The mode of a copy without the ACL, which allows nobody more than the ACL did. Whoever it
/// names becomes one of the group or of the others, so these get only what every entry allows.
fn plain_mode(file: &File) -> Result<u32, Reason> {
    // A descriptor with O_PATH gives no attributes itself.
    let path = format!("/proc/self/fd/{}", file.as_raw_fd());
    let attribute = |name: &str, bytes: &mut [u8]| rustix::fs::getxattr(&path, name, bytes);
    let found = host::permissions(file.metadata(), attribute).map_err(|_| Reason::UnsafeFile)?;
    let mode = found.owner.mode;
    Ok(found.acl.map_or(mode, |acl| {
        // The group bits of the source show the mask.
        let named = acl.users.values().chain(acl.groups.values());
        let all = named.fold(7, |all, entry| all & acl.effective(*entry));
        let group = acl.effective(acl.group) & all;
        mode & !0o077 | u32::from(group) << 3 | mode & u32::from(all)
    }))
}

fn facts(meta: &Metadata, mode: u32, dir: &Metadata) -> FileFacts {
    FileFacts {
        bytes: meta.size(),
        uid: meta.uid(),
        gid: meta.gid(),
        mode,
        mtime: meta.mtime(),
        mtime_ns: meta.mtime_nsec(),
        inode: meta.ino(),
        directory_dev: dir.dev(),
        directory_inode: dir.ino(),
    }
}

pub(super) fn check(
    input: &RestoreInput,
    location: &str,
    peer: Option<&Peer>,
) -> Result<FileFacts, Reason> {
    Ok(inspect(input, location, peer, zfs_mount)?.facts)
}

fn verify_metadata(meta: &Metadata, mode: u32, expected: &FileFacts) -> bool {
    meta.size() == expected.bytes
        && meta.uid() == expected.uid
        && meta.gid() == expected.gid
        && mode == expected.mode
        && meta.mtime() == expected.mtime
        && meta.mtime_nsec() == expected.mtime_ns
}

fn prepare(file: &File, source: &Metadata, target: &FileFacts) -> io::Result<()> {
    fchown(file, Some(target.uid), Some(target.gid))?;
    match rustix::fs::fremovexattr(file, c"system.posix_acl_access") {
        Ok(()) | Err(Errno::NODATA | Errno::OPNOTSUPP) => {}
        Err(error) => return Err(error.into()),
    }
    file.set_permissions(Permissions::from_mode(target.mode))?;
    file.set_times(FileTimes::new().set_modified(source.modified()?))?;
    file.sync_all()
}

fn deadline_ok(deadline: Instant) -> Result<(), Reason> {
    if Instant::now() >= deadline {
        Err(Reason::RestoreTimeout)
    } else {
        Ok(())
    }
}

pub(super) struct Staged {
    file: File,
    input: RestoreInput,
    location: String,
    parent: (u64, u64),
    deadline: Instant,
    peer: Option<Peer>,
    mount: MountCheck,
}

impl Staged {
    pub(super) fn publish(self, connected: &dyn Fn() -> bool) -> Result<(), Reason> {
        let names = self.input.names().ok_or(Reason::BadRequest)?;
        let live = live_root(&self.location)?;
        let dir = live_directory(&live, &names)?;
        (self.mount)(&live, &self.location, names.dataset)?;
        let current = dir.metadata().map_err(|_| Reason::RestoreFailed)?;
        if (current.dev(), current.ino()) != self.parent {
            return Err(Reason::Stale);
        }
        if let Some(peer) = &self.peer {
            may_create(&dir, &target_path(&self.location, &names), peer)?;
        }
        deadline_ok(self.deadline)?;
        if !connected() {
            return Err(Reason::RestoreTimeout);
        }
        match rustix::fs::linkat(&self.file, "", &dir, names.target, AtFlags::EMPTY_PATH) {
            Ok(()) => Ok(()),
            Err(Errno::EXIST) => Err(Reason::DestinationExists),
            Err(_) => Err(Reason::RestoreFailed),
        }
    }
}

pub(super) fn stage(
    input: &RestoreInput,
    location: &str,
    expected: &FileFacts,
    deadline: Instant,
    peer: Option<Peer>,
) -> Result<Staged, Reason> {
    stage_on(input, location, expected, deadline, peer, zfs_mount)
}

fn stage_on(
    input: &RestoreInput,
    location: &str,
    expected: &FileFacts,
    deadline: Instant,
    peer: Option<Peer>,
    mount: MountCheck,
) -> Result<Staged, Reason> {
    deadline_ok(deadline)?;
    let names = input.names().ok_or(Reason::BadRequest)?;
    let opened = inspect(input, location, peer.as_ref(), mount)?;
    if &opened.facts != expected {
        return Err(Reason::Stale);
    }
    let failed = |_| Reason::RestoreFailed;
    // The pinned snapshot is immutable; its entry was checked with O_PATH before opening for data.
    let mut source = open(
        &opened.source_dir,
        names.source,
        OFlags::RDONLY | OFlags::NONBLOCK,
        INSIDE,
        0,
    )
    .map_err(failed)?;
    let meta = source.metadata().map_err(failed)?;
    let same = verify_metadata(&meta, plain_mode(&source)?, expected);
    if !meta.is_file() || meta.ino() != expected.inode || !same {
        return Err(Reason::Stale);
    }
    let mut copy = open(
        &opened.dir,
        ".",
        OFlags::TMPFILE | OFlags::RDWR,
        INSIDE,
        0o600,
    )
    .map_err(failed)?;
    let mut buffer = vec![0_u8; 128 << 10];
    let mut read_back = vec![0_u8; buffer.len()];
    for size in chunks(expected.bytes, buffer.len()) {
        deadline_ok(deadline)?;
        source.read_exact(&mut buffer[..size]).map_err(failed)?;
        copy.write_all(&buffer[..size]).map_err(failed)?;
    }
    prepare(&copy, &meta, expected).map_err(failed)?;
    source.rewind().map_err(failed)?;
    copy.rewind().map_err(failed)?;
    for size in chunks(expected.bytes, buffer.len()) {
        deadline_ok(deadline)?;
        source.read_exact(&mut buffer[..size]).map_err(failed)?;
        copy.read_exact(&mut read_back[..size]).map_err(failed)?;
        if buffer[..size] != read_back[..size] {
            return Err(Reason::RestoreFailed);
        }
    }
    let copied = copy.metadata().map_err(failed)?;
    if !verify_metadata(&copied, copied.mode() & 0o7777, expected) {
        return Err(Reason::RestoreFailed);
    }
    deadline_ok(deadline)?;
    Ok(Staged {
        file: copy,
        input: input.clone(),
        location: location.into(),
        parent: (expected.directory_dev, expected.directory_inode),
        deadline,
        peer,
        mount,
    })
}

fn chunks(bytes: u64, chunk: usize) -> impl Iterator<Item = usize> {
    (0..bytes.div_ceil(chunk as u64))
        .map(move |n| (bytes - n * chunk as u64).min(chunk as u64) as usize)
}

#[cfg(test)]
mod tests;
