//! Linux descriptor-relative file access for the privileged adapter.
#![deny(clippy::undocumented_unsafe_blocks)]

use std::ffi::{CString, c_int, c_long};
use std::fs::{File, FileTimes, Metadata, Permissions};
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::time::Instant;

use libc::{AT_FDCWD, RESOLVE_BENEATH, RESOLVE_NO_SYMLINKS, RESOLVE_NO_XDEV};

use super::{Peer, Reason};
use crate::change::Passphrase;
use crate::dataset::{FileFacts, RestoreInput, RestoreNames, restore::MAX_RESTORE_BYTES};

const RDONLY: u64 = libc::O_RDONLY as u64;
const RDWR: u64 = libc::O_RDWR as u64;
const NONBLOCK: u64 = libc::O_NONBLOCK as u64;
const PATH: u64 = libc::O_PATH as u64;
const DIRECTORY: u64 = libc::O_DIRECTORY as u64;
const TMPFILE: u64 = libc::O_TMPFILE as u64;
const INSIDE: u64 = RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_XDEV;
// Missing from libc for Linux: <linux/fcntl.h> and <asm-generic/socket.h>, same on x86_64 and aarch64.
const AT_EACCESS: c_int = 0x200;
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
    // SAFETY: a zero count only asks for the number of groups.
    let count = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
    let mut groups = vec![0_u32; usize::try_from(count).map_err(|_| io::Error::last_os_error())?];
    // SAFETY: the buffer holds `count` group IDs.
    let filled = unsafe { libc::getgroups(count, groups.as_mut_ptr()) };
    groups.truncate(usize::try_from(filled).map_err(|_| io::Error::last_os_error())?);
    Ok(groups)
}

/// Whether `peer` could create a file in `dir` itself (ADR 0025).
///
/// A scoped thread takes the peer's groups and file-system IDs through raw system
/// calls, which change only that thread, then asks the kernel with `faccessat2`.
/// Leaving UID 0 drops that thread's capability to override file permissions.
fn may_create(dir: &File, peer: &Peer) -> Result<(), Reason> {
    let groups = peer.groups.as_deref().ok_or(Reason::TargetNotWritable)?;
    let mut wanted = groups.to_vec();
    wanted.sort_unstable();
    // Without root, a process can keep but not change its groups, as in tests.
    let keep_groups = own_groups().is_ok_and(|mut own| {
        own.sort_unstable();
        own == wanted
    });
    let fd = dir.as_raw_fd();
    let allowed = std::thread::scope(|scope| {
        let check = scope.spawn(|| {
            // SAFETY: each call takes plain integers or the live `groups` slice and changes only this thread.
            unsafe {
                if !keep_groups
                    && libc::syscall(libc::SYS_setgroups, groups.len(), groups.as_ptr()) != 0
                {
                    return false;
                }
                libc::syscall(libc::SYS_setfsgid, peer.gid);
                libc::syscall(libc::SYS_setfsuid, peer.uid);
                // Each call returns the previous value, so repeating it reads back the current one.
                if libc::syscall(libc::SYS_setfsgid, peer.gid) != c_long::from(peer.gid)
                    || libc::syscall(libc::SYS_setfsuid, peer.uid) != c_long::from(peer.uid)
                {
                    return false;
                }
                libc::syscall(
                    libc::SYS_faccessat2,
                    fd,
                    c"".as_ptr(),
                    libc::W_OK | libc::X_OK,
                    AT_EACCESS | libc::AT_EMPTY_PATH,
                ) == 0
            }
        });
        check.join().unwrap_or(false)
    });
    allowed.then_some(()).ok_or(Reason::TargetNotWritable)
}

fn open(dir: RawFd, name: &str, flags: u64, resolve: u64, mode: u64) -> io::Result<File> {
    let name = CString::new(name)?;
    // SAFETY: open_how is plain integers, so all zeroes is a valid value.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = flags | libc::O_CLOEXEC as u64;
    how.mode = mode;
    how.resolve = resolve;
    // SAFETY: openat2 takes a live C string and a live open_how of the given size.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            dir,
            name.as_ptr(),
            &raw const how,
            size_of::<libc::open_how>(),
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: A successful openat2 returns a new file descriptor owned by the caller.
    Ok(unsafe { File::from_raw_fd(fd as RawFd) })
}

/// Pin the configured key file without opening its data for reading.
pub(super) fn key_file(path: &str) -> Result<File, Reason> {
    let file =
        open(AT_FDCWD, path, PATH, RESOLVE_NO_SYMLINKS, 0).map_err(|_| Reason::UnsafeKeyFile)?;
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

fn mount_id(file: &File, mountinfo: &str, at: &str, source: &str) -> Result<u64, Reason> {
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd()))
        .map_err(|_| Reason::UnsafeFile)?;
    let id = info
        .lines()
        .find_map(|line| line.strip_prefix("mnt_id:\t"))
        .and_then(|id| id.parse().ok())
        .ok_or(Reason::UnsafeFile)?;
    is_zfs_mount(mountinfo, id, at, source)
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

struct Opened {
    source_dir: File,
    dir: File,
    facts: FileFacts,
}

fn live_directory(loc: &str, names: &RestoreNames<'_>) -> Result<(File, File), Reason> {
    if !loc.starts_with('/') {
        return Err(Reason::UnsafeFile);
    }
    let live = open(AT_FDCWD, loc, PATH | DIRECTORY, RESOLVE_NO_SYMLINKS, 0)
        .map_err(|_| Reason::UnsafeFile)?;
    let dir = open(
        live.as_raw_fd(),
        names.directory,
        PATH | DIRECTORY,
        INSIDE,
        0,
    )
    .map_err(|_| Reason::UnsafeFile)?;
    Ok((live, dir))
}

fn inspect(input: &RestoreInput, loc: &str, peer: &Peer) -> Result<Opened, Reason> {
    let names = input.names().ok_or(Reason::BadRequest)?;
    let (live, dir) = live_directory(loc, &names)?;
    let mounted = format!(".zfs/snapshot/{}", names.snapshot);
    // O_PATH may return the automount trigger instead of entering the snapshot mount.
    let snap_dir = open(
        live.as_raw_fd(),
        &mounted,
        RDONLY | DIRECTORY,
        RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS,
        0,
    )
    .map_err(|_| Reason::UnsafeFile)?;
    let paths = mounts()?;
    let base_id = mount_id(&live, &paths, loc, names.dataset)?;
    let snap_path = format!("{}/{mounted}", loc.trim_end_matches('/'));
    if mount_id(&snap_dir, &paths, &snap_path, &input.snapshot)? == base_id {
        return Err(Reason::UnsafeFile);
    }

    let source_dir = open(
        snap_dir.as_raw_fd(),
        names.directory,
        PATH | DIRECTORY,
        INSIDE,
        0,
    )
    .map_err(|_| Reason::UnsafeFile)?;
    let source = open(source_dir.as_raw_fd(), names.source, PATH, INSIDE, 0)
        .map_err(|_| Reason::UnsafeFile)?;
    let meta = source.metadata().map_err(|_| Reason::UnsafeFile)?;
    if !meta.is_file() || meta.mode() & 0o6000 != 0 {
        return Err(Reason::UnsafeFile);
    }
    if meta.size() > MAX_RESTORE_BYTES {
        return Err(Reason::FileTooLarge);
    }
    match open(dir.as_raw_fd(), names.target, PATH, INSIDE, 0) {
        Ok(_) => return Err(Reason::DestinationExists),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(_) => return Err(Reason::UnsafeFile),
    }
    may_create(&dir, peer)?;
    let parent = dir.metadata().map_err(|_| Reason::UnsafeFile)?;
    let facts = facts(&meta, &parent);
    Ok(Opened {
        source_dir,
        dir,
        facts,
    })
}

fn facts(meta: &Metadata, dir: &Metadata) -> FileFacts {
    FileFacts {
        bytes: meta.size(),
        uid: meta.uid(),
        gid: meta.gid(),
        mode: meta.mode() & 0o7777,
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
    peer: &Peer,
) -> Result<FileFacts, Reason> {
    Ok(inspect(input, location, peer)?.facts)
}

fn verify_metadata(meta: &Metadata, expected: &FileFacts) -> bool {
    meta.size() == expected.bytes
        && meta.uid() == expected.uid
        && meta.gid() == expected.gid
        && meta.mode() & 0o7777 == expected.mode
        && meta.mtime() == expected.mtime
        && meta.mtime_nsec() == expected.mtime_ns
}

fn prepare(file: &File, source: &Metadata, target: &FileFacts) -> io::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: The descriptor owns the unnamed staging inode.
    if unsafe { libc::fchown(fd, target.uid, target.gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The descriptor is live and the attribute name is a static C string.
    if unsafe { libc::fremovexattr(fd, c"system.posix_acl_access".as_ptr()) } != 0 {
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(libc::ENODATA | libc::EOPNOTSUPP)) {
            return Err(error);
        }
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
    target: CString,
    input: RestoreInput,
    location: String,
    parent: (u64, u64),
    deadline: Instant,
    peer: Peer,
}

impl Staged {
    pub(super) fn publish(self, connected: &dyn Fn() -> bool) -> Result<(), Reason> {
        let names = self.input.names().ok_or(Reason::BadRequest)?;
        let (live, dir) = live_directory(&self.location, &names)?;
        mount_id(&live, &mounts()?, &self.location, names.dataset)?;
        let current = dir.metadata().map_err(|_| Reason::RestoreFailed)?;
        if (current.dev(), current.ino()) != self.parent {
            return Err(Reason::Stale);
        }
        may_create(&dir, &self.peer)?;
        deadline_ok(self.deadline)?;
        if !connected() {
            return Err(Reason::RestoreTimeout);
        }
        // SAFETY: Both descriptors remain live and both path arguments are C strings.
        if unsafe {
            libc::linkat(
                self.file.as_raw_fd(),
                c"".as_ptr(),
                dir.as_raw_fd(),
                self.target.as_ptr(),
                libc::AT_EMPTY_PATH,
            )
        } == 0
        {
            Ok(())
        } else if io::Error::last_os_error().kind() == io::ErrorKind::AlreadyExists {
            Err(Reason::DestinationExists)
        } else {
            Err(Reason::RestoreFailed)
        }
    }
}

pub(super) fn stage(
    input: &RestoreInput,
    location: &str,
    expected: &FileFacts,
    deadline: Instant,
    peer: Peer,
) -> Result<Staged, Reason> {
    deadline_ok(deadline)?;
    let names = input.names().ok_or(Reason::BadRequest)?;
    let opened = inspect(input, location, &peer)?;
    if &opened.facts != expected {
        return Err(Reason::Stale);
    }
    let failed = |_| Reason::RestoreFailed;
    // The pinned snapshot is immutable; its entry was checked with O_PATH before opening for data.
    let mut source = open(
        opened.source_dir.as_raw_fd(),
        names.source,
        RDONLY | NONBLOCK,
        INSIDE,
        0,
    )
    .map_err(failed)?;
    let meta = source.metadata().map_err(failed)?;
    if !meta.is_file() || meta.ino() != expected.inode || !verify_metadata(&meta, expected) {
        return Err(Reason::Stale);
    }
    let mut writer =
        open(opened.dir.as_raw_fd(), ".", TMPFILE | RDWR, INSIDE, 0o600).map_err(failed)?;
    let mut copy = writer.try_clone().map_err(failed)?;
    let mut buffer = vec![0_u8; 128 << 10];
    let mut read_back = vec![0_u8; buffer.len()];
    for size in chunks(expected.bytes, buffer.len()) {
        deadline_ok(deadline)?;
        source.read_exact(&mut buffer[..size]).map_err(failed)?;
        writer.write_all(&buffer[..size]).map_err(failed)?;
    }
    prepare(&writer, &meta, expected).map_err(failed)?;
    drop(writer);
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
    if !verify_metadata(&copy.metadata().map_err(failed)?, expected) {
        return Err(Reason::RestoreFailed);
    }
    deadline_ok(deadline)?;
    Ok(Staged {
        file: copy,
        target: CString::new(names.target).map_err(|_| Reason::BadRequest)?,
        input: input.clone(),
        location: location.into(),
        parent: (expected.directory_dev, expected.directory_inode),
        deadline,
        peer,
    })
}

fn chunks(bytes: u64, chunk: usize) -> impl Iterator<Item = usize> {
    (0..bytes.div_ceil(chunk as u64))
        .map(move |n| (bytes - n * chunk as u64).min(chunk as u64) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    fn directory(mode: u32) -> (std::path::PathBuf, File) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("zfsui-may-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
        let file = open(AT_FDCWD, path.to_str().unwrap(), PATH | DIRECTORY, 0, 0).unwrap();
        (path, file)
    }

    #[test]
    fn a_restore_target_needs_the_peers_own_write_permission() {
        let me = Peer::current();
        if me.uid == 0 {
            // Root may write anywhere; the Debian guest checks other accounts.
            return;
        }
        let (open_path, open_dir) = directory(0o700);
        assert_eq!(may_create(&open_dir, &me), Ok(()));
        let (closed_path, closed_dir) = directory(0o500);
        assert_eq!(may_create(&closed_dir, &me), Err(Reason::TargetNotWritable));
        let unknown = Peer {
            groups: None,
            ..me.clone()
        };
        assert_eq!(
            may_create(&open_dir, &unknown),
            Err(Reason::TargetNotWritable)
        );
        // The check ran in its own thread; this one may still write here.
        std::fs::write(open_path.join("still-mine"), b"").unwrap();
        for path in [open_path, closed_path] {
            std::fs::set_permissions(&path, Permissions::from_mode(0o700)).unwrap();
            std::fs::remove_dir_all(path).unwrap();
        }
    }

    #[test]
    fn the_socket_reports_the_peers_groups() {
        let (ours, _theirs) = UnixStream::pair().unwrap();
        let mut reported = peer_groups(ours.as_raw_fd()).unwrap();
        let mut own = own_groups().unwrap();
        reported.sort_unstable();
        own.sort_unstable();
        assert_eq!(reported, own);
    }

    #[test]
    fn mount_identity_requires_the_exact_zfs_root_at_the_expected_location() {
        let entry = "77 20 0:44 / /mnt/my\\040docs rw - zfs tank/my\\040docs rw\n";
        assert!(is_zfs_mount(entry, 77, "/mnt/my docs", "tank/my docs"));
        assert!(!is_zfs_mount(entry, 78, "/mnt/my docs", "tank/my docs"));
        assert!(!is_zfs_mount(entry, 77, "/mnt/my docs", "tank/other"));
        assert!(!is_zfs_mount(
            &entry.replace("44 / /mnt", "44 /sub /mnt"),
            77,
            "/mnt/my docs",
            "tank/my docs"
        ));
        assert!(!is_zfs_mount(
            &entry.replace("- zfs", "- ext4"),
            77,
            "/mnt/my docs",
            "tank/my docs"
        ));
    }
}
