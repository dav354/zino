//! Zino's own files in directories of root, read and replaced without following a link.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::Arc;

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;

use zino_core::schedule::timer::{self, Own};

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
        Self::checked(dir, owner)
    }

    fn checked(dir: OwnedFd, owner: u32) -> io::Result<Self> {
        let stat = rustix::fs::fstat(&dir)?;
        match stat.st_uid == owner && stat.st_mode & 0o022 == 0 {
            true => Ok(Self { dir, owner }),
            false => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }

    /// The directory `name` in this one, under the same rules.
    fn below(&self, name: &CStr) -> io::Result<Self> {
        let dir = rustix::fs::openat(&self.dir, name, DIRECTORY, Mode::empty())?;
        Self::checked(dir, self.owner)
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

/// The drop-ins of Zino for timers, one directory for each timer.
#[derive(Clone)]
pub struct TimerFiles(Arc<Directory>);

impl TimerFiles {
    pub fn open(units: &Path, owner: u32) -> io::Result<Self> {
        Directory::open(units, owner).map(|units| Self(Arc::new(units)))
    }

    /// The names of the directory and of the file for `timer`.
    fn names(timer: &str) -> io::Result<(CString, CString)> {
        match timer.contains('/') {
            true => Err(io::ErrorKind::InvalidInput.into()),
            false => Ok((
                CString::new(format!("{timer}.d"))?,
                CString::new(timer::OWN_NAME)?,
            )),
        }
    }

    /// What Zino's files hold, for every timer whose name begins with `prefix` and that has a
    /// directory for drop-ins.
    pub fn all(&self, prefix: &str) -> io::Result<BTreeMap<String, Own>> {
        let mut found = BTreeMap::new();
        for entry in rustix::fs::Dir::read_from(&self.0.dir)? {
            let entry = entry?;
            let name = entry.file_name().to_str().unwrap_or_default();
            if let Some(timer) = name.strip_suffix(".d")
                && timer.starts_with(prefix)
                && timer.ends_with(".timer")
            {
                found.insert(timer.to_owned(), self.read(timer)?);
            }
        }
        Ok(found)
    }

    pub fn read(&self, timer: &str) -> io::Result<Own> {
        let (directory, name) = Self::names(timer)?;
        let content = match self.0.below(&directory) {
            Ok(directory) => directory.read(&name)?,
            Err(error) => match error.kind() {
                io::ErrorKind::NotFound => Content::Missing,
                // A link, a file, or a directory that others can change.
                io::ErrorKind::PermissionDenied => Content::Foreign,
                _ if matches!(
                    Errno::from_io_error(&error),
                    Some(Errno::LOOP | Errno::NOTDIR)
                ) =>
                {
                    Content::Foreign
                }
                _ => return Err(error),
            },
        };
        Ok(match content {
            Content::Missing => Own::None,
            Content::Text(text) => Own::of(&text),
            Content::Foreign => Own::Foreign,
        })
    }

    /// Give `timer` a file with this text, or remove its file. One that is not Zino's stays, and
    /// a directory goes only once it is empty.
    pub fn replace(&self, timer: &str, text: Option<&str>) -> io::Result<()> {
        let (directory, name) = Self::names(timer)?;
        if self.read(timer)? == Own::Foreign {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let units = &self.0.dir;
        let mode = Mode::from_raw_mode(0o755);
        let mut created = false;
        if text.is_some() {
            match rustix::fs::mkdirat(units, &directory, mode) {
                Ok(()) => created = true,
                Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match self.0.below(&directory) {
            Ok(own) => {
                if created {
                    // Whatever the umask is, `serve` can read it.
                    rustix::fs::fchmod(&own.dir, mode)?;
                    rustix::fs::fsync(units)?;
                }
                own.replace(&name, text)?;
            }
            Err(error) if text.is_none() && error.kind() == io::ErrorKind::NotFound => {
                return Ok(());
            }
            Err(error) => return Err(error),
        }
        if text.is_none() {
            match rustix::fs::unlinkat(units, &directory, AtFlags::REMOVEDIR) {
                Ok(()) => rustix::fs::fsync(units)?,
                // Someone else has a file there.
                Err(Errno::NOTEMPTY) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::PathBuf;

    use super::*;
    use zino_core::calendar::Calendar;

    const TIMER: &str = "zfs-scrub-monthly@my-pool_1:x.timer";

    struct Units(PathBuf);

    impl Units {
        fn new(name: &str) -> Self {
            let name = format!("zino-own-{name}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir(&dir).unwrap();
            fs::set_permissions(&dir, Permissions::from_mode(0o755)).unwrap();
            Self(dir)
        }

        fn files(&self) -> TimerFiles {
            let owner = fs::metadata(&self.0).unwrap().uid();
            TimerFiles::open(&self.0, owner).unwrap()
        }

        fn directory(&self) -> PathBuf {
            self.0.join(format!("{TIMER}.d"))
        }

        fn file(&self) -> PathBuf {
            self.directory().join("zino.conf")
        }
    }

    impl Drop for Units {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn text(at: &str) -> String {
        timer::write(&Calendar::parse(at).unwrap())
    }

    #[test]
    fn a_file_comes_and_goes_with_its_directory() {
        let units = Units::new("comes");
        let files = units.files();
        assert_eq!(files.read(TIMER).unwrap(), Own::None);
        files.replace(TIMER, None).unwrap();
        files.replace(TIMER, Some(&text("daily"))).unwrap();
        // As a killed helper leaves it.
        let left = units.directory().join(".zino.conf.new");
        fs::write(&left, "half").unwrap();
        files.replace(TIMER, Some(&text("weekly"))).unwrap();
        assert!(!left.exists());
        let weekly = Own::Time(Calendar::parse("weekly").unwrap());
        assert_eq!(files.read(TIMER).unwrap(), weekly);
        let mode = |path| fs::metadata(path).unwrap().mode() & 0o7777;
        assert_eq!(mode(units.file()), 0o644);
        fs::write(&left, "half").unwrap();
        files.replace(TIMER, None).unwrap();
        assert!(!units.directory().exists());

        // A drop-in of the operator keeps the directory.
        files.replace(TIMER, Some(&text("daily"))).unwrap();
        fs::write(units.directory().join("later.conf"), "").unwrap();
        files.replace(TIMER, None).unwrap();
        assert!(units.directory().exists() && !units.file().exists());

        files.replace(TIMER, Some(&text("daily"))).unwrap();
        let hand = "zfs-scrub-monthly@tank.timer";
        fs::create_dir(units.0.join(format!("{hand}.d"))).unwrap();
        fs::write(units.0.join(format!("{hand}.d/zino.conf")), "").unwrap();
        for other in ["zfs-scrub@tank.service.d", "sanoid.timer.d"] {
            fs::create_dir(units.0.join(other)).unwrap();
        }
        let daily = Own::Time(Calendar::parse("daily").unwrap());
        let all = [(TIMER, daily), (hand, Own::Foreign)];
        let all = all.map(|(timer, own)| (timer.to_owned(), own));
        assert_eq!(files.all("zfs-scrub-").unwrap(), all.into());
        assert!(files.all("zino-").unwrap().is_empty());
        for name in ["../x.timer", "a/b.timer", "a\0b.timer"] {
            assert!(files.replace(name, Some(&text("daily"))).is_err());
        }
    }

    #[test]
    fn only_a_new_directory_gets_its_mode() {
        let units = Units::new("mode");
        let files = units.files();
        let mode = |path| fs::metadata(path).unwrap().mode() & 0o7777;
        let create = || {
            // SAFETY: only the umask and the working directory stop being shared, for a thread
            // that ends right after.
            unsafe { rustix::thread::unshare_unsafe(rustix::thread::UnshareFlags::FS) }.unwrap();
            rustix::process::umask(Mode::from_raw_mode(0o077));
            files.replace(TIMER, Some(&text("daily"))).unwrap();
        };
        std::thread::scope(|scope| scope.spawn(create).join().unwrap());
        assert_eq!(mode(units.directory()), 0o755);
        assert_eq!(mode(units.file()), 0o644);

        fs::set_permissions(units.directory(), Permissions::from_mode(0o700)).unwrap();
        files.replace(TIMER, Some(&text("weekly"))).unwrap();
        assert_eq!(mode(units.directory()), 0o700);
    }

    #[test]
    fn what_is_not_zinos_stays() {
        let units = Units::new("stays");
        let files = units.files();
        let refused = || {
            assert_eq!(files.read(TIMER).unwrap(), Own::Foreign);
            assert!(files.replace(TIMER, Some(&text("daily"))).is_err());
            assert!(files.replace(TIMER, None).is_err());
        };
        files.replace(TIMER, Some(&text("daily"))).unwrap();
        let mine = format!("{}# mine\n", text("daily"));
        fs::write(units.file(), &mine).unwrap();
        refused();
        assert_eq!(fs::read_to_string(units.file()).unwrap(), mine);

        // Right contents, but others can change them.
        fs::write(units.file(), text("daily")).unwrap();
        fs::set_permissions(units.file(), Permissions::from_mode(0o666)).unwrap();
        refused();

        let target = units.0.join("target");
        fs::write(&target, text("daily")).unwrap();
        fs::remove_file(units.file()).unwrap();
        symlink(&target, units.file()).unwrap();
        refused();
        fs::remove_file(units.file()).unwrap();
        fs::create_dir(units.file()).unwrap();
        refused();

        // The same for the directory.
        fs::remove_dir_all(units.directory()).unwrap();
        let elsewhere = units.0.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, units.directory()).unwrap();
        refused();
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        fs::remove_file(units.directory()).unwrap();
        fs::create_dir(units.directory()).unwrap();
        fs::set_permissions(units.directory(), Permissions::from_mode(0o777)).unwrap();
        refused();

        fs::set_permissions(&units.0, Permissions::from_mode(0o777)).unwrap();
        let owner = fs::metadata(&units.0).unwrap().uid();
        assert!(TimerFiles::open(&units.0, owner).is_err());
        fs::set_permissions(&units.0, Permissions::from_mode(0o755)).unwrap();
        assert!(TimerFiles::open(&units.0, owner + 1).is_err());
    }
}
