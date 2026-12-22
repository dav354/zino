//! Linux descriptor-relative file access for the privileged adapter.
#![deny(clippy::undocumented_unsafe_blocks)]

use std::ffi::{CString, c_char, c_int, c_long};
use std::fs::{File, FileTimes, Metadata, Permissions};
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::time::Instant;

use super::Reason;
use crate::change::Passphrase;
use crate::dataset::{FileFacts, RestoreInput, RestoreNames, restore::MAX_RESTORE_BYTES};

const AT_FDCWD: RawFd = -100;
const AT_EMPTY_PATH: c_int = 0x1000;
const RDONLY: u64 = 0;
const RDWR: u64 = 2;
const NONBLOCK: u64 = 0o4000;
const PATH: u64 = 0o10000000;
const CLOEXEC: u64 = 0o2000000;
#[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
const DIRECTORY: u64 = 0o40000;
#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
const DIRECTORY: u64 = 0o200000;
const TMPFILE: u64 = 0o20000000 | DIRECTORY;
const NO_XDEV: u64 = 0x01;
const NO_SYMLINKS: u64 = 0x04;
const BENEATH: u64 = 0x08;
const INSIDE: u64 = BENEATH | NO_SYMLINKS | NO_XDEV;

#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
}

unsafe extern "C" {
    fn syscall(number: c_long, ...) -> c_long;
    fn fchown(fd: c_int, owner: u32, group: u32) -> c_int;
    fn fremovexattr(fd: c_int, name: *const c_char) -> c_int;
    fn linkat(
        from: c_int,
        old: *const c_char,
        to: c_int,
        new: *const c_char,
        flags: c_int,
    ) -> c_int;
}

fn open(dir: RawFd, name: &str, flags: u64, resolve: u64, mode: u64) -> io::Result<File> {
    if !cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let name = CString::new(name)?;
    let how = OpenHow {
        flags: flags | CLOEXEC,
        mode,
        resolve,
    };
    // SAFETY: Linux openat2 on these architectures takes a live C string and open_how.
    let fd = unsafe {
        syscall(
            437,
            dir,
            name.as_ptr(),
            &how as *const OpenHow,
            size_of::<OpenHow>(),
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
    let file = open(AT_FDCWD, path, PATH, NO_SYMLINKS, 0).map_err(|_| Reason::UnsafeKeyFile)?;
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
    let live =
        open(AT_FDCWD, loc, PATH | DIRECTORY, NO_SYMLINKS, 0).map_err(|_| Reason::UnsafeFile)?;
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

fn inspect(input: &RestoreInput, loc: &str) -> Result<Opened, Reason> {
    let names = input.names().ok_or(Reason::BadRequest)?;
    let (live, dir) = live_directory(loc, &names)?;
    let mounted = format!(".zfs/snapshot/{}", names.snapshot);
    // O_PATH may return the automount trigger instead of entering the snapshot mount.
    let snap_dir = open(
        live.as_raw_fd(),
        &mounted,
        RDONLY | DIRECTORY,
        BENEATH | NO_SYMLINKS,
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

pub(super) fn check(input: &RestoreInput, location: &str) -> Result<FileFacts, Reason> {
    Ok(inspect(input, location)?.facts)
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
    if unsafe { fchown(fd, target.uid, target.gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The descriptor is live and the attribute name is a static C string.
    if unsafe { fremovexattr(fd, c"system.posix_acl_access".as_ptr()) } != 0 {
        let error = io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(61 | 95)) {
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
        deadline_ok(self.deadline)?;
        if !connected() {
            return Err(Reason::RestoreTimeout);
        }
        // SAFETY: Both descriptors remain live and both path arguments are C strings.
        if unsafe {
            linkat(
                self.file.as_raw_fd(),
                c"".as_ptr(),
                dir.as_raw_fd(),
                self.target.as_ptr(),
                AT_EMPTY_PATH,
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
) -> Result<Staged, Reason> {
    deadline_ok(deadline)?;
    let names = input.names().ok_or(Reason::BadRequest)?;
    let opened = inspect(input, location)?;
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
    })
}

fn chunks(bytes: u64, chunk: usize) -> impl Iterator<Item = usize> {
    (0..bytes.div_ceil(chunk as u64))
        .map(move |n| (bytes - n * chunk as u64).min(chunk as u64) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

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
