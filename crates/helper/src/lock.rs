//! One native write at a time, across every helper on the host (ADR 0030).

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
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
        match file.try_lock() {
            Ok(()) => Ok(Writing(file)),
            Err(TryLockError::WouldBlock) => Err(Reason::Busy),
            Err(TryLockError::Error(_)) => Err(Reason::LockFailed),
        }
    }
}

impl Writing {
    /// The same lock for work that nobody may wait for any more.
    pub(super) fn keep(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }
}

impl AsFd for Writing {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// Work on files away from the other answers. `lock` stays held until it ends, even if nobody
/// waits for it any more.
pub(super) async fn blocking<T: Send + 'static>(
    lock: Option<&Writing>,
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let held = lock.map(Writing::keep).transpose()?;
    let work = tokio::task::spawn_blocking(move || {
        let done = work();
        drop(held);
        done
    });
    work.await.map_err(io::Error::other)?
}
