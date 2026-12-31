//! The socket of a `serve` run by hand, which no other account of the host can reach or take
//! (ADR 0057).

use std::fmt;
use std::fs::{self, File, Permissions};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{FlockOperation, Mode, OFlags};
use rustix::io::Errno;
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, UCred};
use tokio::net::{UnixListener, UnixStream};

const NAME: &str = "zino.sock";

/// The directory that systemd-logind keeps for `uid` while it is logged in.
///
/// Fixed, because `$XDG_RUNTIME_DIR` may still name the one of another account after `su`.
pub fn runtime_directory(uid: u32) -> PathBuf {
    Path::new("/run/user").join(uid.to_string())
}

/// Why there is no socket to listen on.
#[derive(Debug)]
pub enum StartError {
    NoDirectory(PathBuf),
    /// Another account could replace what is there, or it is no socket of this one.
    Unsafe(PathBuf, &'static str),
    /// The process that listens, unless it is too busy to say.
    Running(PathBuf, Option<i32>),
    Io(PathBuf, io::Error),
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDirectory(dir) => write!(
                f,
                "{} does not exist. It comes with a login, for example over SSH, but not with su or sudo",
                dir.display()
            ),
            Self::Unsafe(path, why) => write!(f, "{} {why}", path.display()),
            Self::Running(path, Some(pid)) => {
                write!(f, "process {pid} already listens on {}", path.display())
            }
            Self::Running(path, None) => {
                write!(f, "another process already listens on {}", path.display())
            }
            Self::Io(path, error) => write!(f, "cannot listen on {}: {error}", path.display()),
        }
    }
}

/// Accepts only its own account and root. Removes its socket when dropped.
#[derive(Debug)]
pub struct Private {
    listener: UnixListener,
    path: PathBuf,
    /// Device and inode, because a later `serve` may own the path by then.
    file: (u64, u64),
    account: u32,
}

impl Private {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The next connection of somebody who may connect.
    pub(crate) async fn accept(&self) -> io::Result<UnixStream> {
        loop {
            let (stream, _) = self.listener.accept().await?;
            match stream.peer_cred() {
                Ok(peer) if may_connect(peer.uid(), self.account) => return Ok(stream),
                Ok(peer) => eprintln!("zino: refused a connection of user ID {}", peer.uid()),
                Err(error) => eprintln!("zino: refused a connection of nobody known: {error}"),
            }
        }
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        // Before the listener closes, so that no start finds a socket that is about to go.
        if fs::symlink_metadata(&self.path).is_ok_and(|now| (now.dev(), now.ino()) == self.file) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// The mode of the socket keeps others out. This also holds if root changed it.
fn may_connect(peer: u32, account: u32) -> bool {
    peer == account || peer == 0
}

/// Listen in `directory` as `account`, which has to own it.
pub fn bind(directory: &Path, account: u32) -> Result<Private, StartError> {
    let path = directory.join(NAME);
    let failed = |error: io::Error| StartError::Io(path.clone(), error);
    // Held until the end: two starts could otherwise both replace the same leftover.
    let opened = open(directory, account)?;
    match rustix::fs::flock(&opened, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => {}
        Err(Errno::WOULDBLOCK) => return Err(StartError::Running(path, None)),
        Err(error) => return Err(failed(error.into())),
    }
    match fs::symlink_metadata(&path) {
        Ok(found) if !found.file_type().is_socket() || found.uid() != account => {
            let why = "is not a socket of this account. Look at it and remove it";
            return Err(StartError::Unsafe(path, why));
        }
        Ok(_) => match listening(&path) {
            Ok(peer) => {
                let pid = peer.map(|peer| peer.pid.as_raw_nonzero().get());
                return Err(StartError::Running(path, pid));
            }
            Err(Errno::CONNREFUSED) => fs::remove_file(&path).map_err(failed)?,
            Err(error) => return Err(failed(error.into())),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(failed(error)),
    }
    let listener = UnixListener::bind(&path).map_err(failed)?;
    // Until then the directory and the check of the peer keep others out.
    fs::set_permissions(&path, Permissions::from_mode(0o600)).map_err(failed)?;
    let made = fs::symlink_metadata(&path).map_err(failed)?;
    Ok(Private {
        listener,
        file: (made.dev(), made.ino()),
        account,
        path,
    })
}

/// The directory itself, if nobody else can put or replace anything in it.
fn open(directory: &Path, account: u32) -> Result<File, StartError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let failed = |error: io::Error| StartError::Io(directory.to_owned(), error);
    let opened = match rustix::fs::open(directory, flags, Mode::empty()) {
        Ok(opened) => File::from(opened),
        Err(Errno::NOENT) => return Err(StartError::NoDirectory(directory.to_owned())),
        // The kernel says either of them for a link.
        Err(Errno::NOTDIR | Errno::LOOP) => {
            let why = "is a link or a file instead of a directory";
            return Err(StartError::Unsafe(directory.to_owned(), why));
        }
        Err(error) => return Err(failed(error.into())),
    };
    let found = opened.metadata().map_err(failed)?;
    if found.uid() != account || found.mode() & 0o022 != 0 {
        let why = "belongs to another account or can be changed by one";
        return Err(StartError::Unsafe(directory.to_owned(), why));
    }
    Ok(opened)
}

/// Who listens at `path`. A full queue also means that somebody does, but not who.
fn listening(path: &Path) -> rustix::io::Result<Option<UCred>> {
    // Without waiting, because a stopped process never makes room.
    let flags = SocketFlags::NONBLOCK | SocketFlags::CLOEXEC;
    let client: OwnedFd =
        rustix::net::socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None)?;
    match rustix::net::connect(&client, &SocketAddrUnix::new(path)?) {
        Ok(()) => rustix::net::sockopt::socket_peercred(&client).map(Some),
        Err(Errno::AGAIN) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_account_and_root_may_connect() {
        assert!(may_connect(1000, 1000) && may_connect(0, 1000));
        assert!(!may_connect(1001, 1000) && !may_connect(65534, 1000));
    }

    #[test]
    fn the_directory_does_not_follow_the_environment() {
        assert_eq!(runtime_directory(1000), Path::new("/run/user/1000"));
    }
}
