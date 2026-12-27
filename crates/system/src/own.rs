//! Zino's own files in directories of root, read and replaced without following a link.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;

/// None of Zino's files comes near this size.
const MAX_SIZE: u64 = 64 * 1024;
const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// A directory that nobody but its owner can change.
pub struct Directory {
    dir: OwnedFd,
    /// Who must own it and the files: root in production.
    owner: u32,
}

/// What stands under the name of a file of Zino.
#[derive(Debug, PartialEq, Eq)]
pub enum Content {
    Missing,
    Text(String),
    /// No text in a regular file that only the owner can change.
    Foreign,
}

fn open(at: &OwnedFd, name: &CStr, flags: OFlags, mode: u32) -> rustix::io::Result<File> {
    // Neither a link nor a pipe leads anywhere else.
    let flags = flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    rustix::fs::openat(at, name, flags, Mode::from_raw_mode(mode)).map(File::from)
}

fn absent(removed: rustix::io::Result<()>) -> rustix::io::Result<()> {
    match removed {
        Err(Errno::NOENT) => Ok(()),
        other => other,
    }
}

/// A new file waits under this name. What reads the directory skips it: it is hidden and does not
/// end like the others.
fn waiting(name: &CStr) -> io::Result<CString> {
    Ok(CString::new([b".", name.to_bytes(), b".new"].concat())?)
}

impl Directory {
    pub fn open(path: &Path, owner: u32) -> io::Result<Self> {
        let dir = rustix::fs::open(path, DIRECTORY, Mode::empty())?;
        let stat = rustix::fs::fstat(&dir)?;
        match stat.st_uid == owner && stat.st_mode & 0o022 == 0 {
            true => Ok(Self { dir, owner }),
            false => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }

    pub fn read(&self, name: &CStr) -> io::Result<Content> {
        let mut file = match open(&self.dir, name, OFlags::RDONLY, 0) {
            Err(Errno::NOENT) => return Ok(Content::Missing),
            // A link or a socket.
            Err(Errno::LOOP | Errno::NXIO) => return Ok(Content::Foreign),
            file => file?,
        };
        let stat = rustix::fs::fstat(&file)?;
        let mut text = Vec::new();
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
            || stat.st_uid != self.owner
            || stat.st_mode & 0o022 != 0
        {
            return Ok(Content::Foreign);
        }
        (&mut file).take(MAX_SIZE + 1).read_to_end(&mut text)?;
        Ok(match String::from_utf8(text) {
            Ok(text) if text.len() as u64 <= MAX_SIZE => Content::Text(text),
            _ => Content::Foreign,
        })
    }

    /// Replace the file in one step, or remove it.
    pub fn replace(&self, name: &CStr, text: Option<&str>) -> io::Result<()> {
        let new = waiting(name)?;
        let remove = |name: &CStr| absent(rustix::fs::unlinkat(&self.dir, name, AtFlags::empty()));
        // Left behind by a helper that was killed.
        remove(&new)?;
        match text {
            None => remove(name)?,
            Some(text) => {
                let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL;
                let mut file = open(&self.dir, &new, flags, 0o600)?;
                file.write_all(text.as_bytes())?;
                rustix::fs::fchmod(&file, Mode::from_raw_mode(0o644))?;
                file.sync_all()?;
                rustix::fs::renameat(&self.dir, &new, &self.dir, name)?;
            }
        }
        rustix::fs::fsync(&self.dir)?;
        Ok(())
    }
}
