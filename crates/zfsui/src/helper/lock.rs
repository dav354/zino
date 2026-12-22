//! One native write at a time, across every helper on the host (ADR 0035).

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::Reason;

/// Where the lock file lives. It is never removed: a second file would be a second lock.
pub struct WriteLock(Option<PathBuf>);

/// The right to run native writes. A command that inherits this descriptor
/// keeps the lock until it exits, even if the helper is gone by then.
pub struct Writing(File);

impl WriteLock {
    /// Shared by all helpers whose sockets lie in the same root-owned directory.
    pub fn beside(socket: &Path) -> Self {
        Self(Some(socket.with_file_name("write.lock")))
    }

    /// For a single request outside a serving helper, with nothing to exclude.
    pub(super) fn alone() -> Self {
        Self(None)
    }

    /// Refuse rather than wait: a queued plan could run after its state changed.
    pub fn acquire(&self) -> Result<Writing, Reason> {
        let Some(path) = &self.0 else {
            return File::open("/dev/null")
                .map(Writing)
                .map_err(|_| Reason::LockFailed);
        };
        // A new open file description every time, so this also excludes our own requests.
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .map_err(|_| Reason::LockFailed)?;
        // SAFETY: the descriptor is live; flock touches no memory.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Writing(file));
        }
        Err(match io::Error::last_os_error().kind() {
            io::ErrorKind::WouldBlock => Reason::Busy,
            _ => Reason::LockFailed,
        })
    }
}

impl AsFd for Writing {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
