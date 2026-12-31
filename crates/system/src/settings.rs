//! The files with the settings of Zino (ADR 0052). Everything here runs with the rights of the
//! calling thread, which the helper gives those of the person first.

use std::ffi::OsStr;
use std::fs::{File, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, CWD, Mode, OFlags, ResolveFlags};
use rustix::io::Errno;

use zino_core::config::{self, Change, MAX_SIZE, PERSON_FILE, Unchangeable};
use zino_core::reason::Reason;

/// A new file waits under this name, beside the real one.
const WAITING: &str = ".config.toml.zino";
/// Links are fine, since people link their settings from elsewhere, but not those of `/proc`: they
/// would lead to files that this process has open.
const PLAIN: ResolveFlags = ResolveFlags::NO_MAGICLINKS;

/// A file as it was read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub text: String,
    /// Tells whether the file is still the same; `None` if there was none.
    pub version: Option<String>,
}

#[derive(Debug)]
pub enum Refused {
    /// The file changed since it was read.
    Changed,
    File(Unchangeable),
    /// The home is missing, the directory cannot be written, or the file belongs to someone else.
    Io(io::Error),
}

impl From<io::Error> for Refused {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<Refused> for Reason {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::Changed => Self::Stale,
            Refused::File(_) => Self::SettingsUnclear,
            Refused::Io(_) => Self::SettingsUnreachable,
        }
    }
}

fn open(at: &Path, flags: OFlags) -> io::Result<File> {
    // A pipe must not keep the thread waiting.
    let flags = flags | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = rustix::fs::openat2(CWD, at, flags, Mode::empty(), PLAIN)?;
    Ok(file.into())
}

/// Read the settings of a person. A missing file is empty.
pub fn read(path: &Path) -> io::Result<Found> {
    content(open(path, OFlags::RDONLY))
}

/// Read the settings of the host, whose path only root can change. systemd refuses `openat2` to a
/// service with `RestrictSUIDSGID`, as `serve` is one.
pub fn read_host(path: &Path) -> io::Result<Found> {
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = rustix::fs::openat(CWD, path, flags, Mode::empty());
    content(file.map(File::from).map_err(io::Error::from))
}

pub(crate) fn content(file: io::Result<File>) -> io::Result<Found> {
    let mut file = match file {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Found::default()),
        file => file?,
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // One byte more shows that it is too large.
    let mut text = Vec::new();
    (&mut file)
        .take(MAX_SIZE as u64 + 1)
        .read_to_end(&mut text)?;
    let text = String::from_utf8(text).map_err(|_| io::ErrorKind::InvalidData)?;
    let version = format!(
        "{}-{}-{}-{}.{}-{}.{}",
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    );
    Ok(Found {
        text,
        version: Some(version),
    })
}

/// The file of the person whose home this is.
pub fn person_file(home: &Path) -> PathBuf {
    home.join(PERSON_FILE)
}

/// Change one key in the file of a person, if the file is still the one that was `seen`.
///
/// The new file takes the place of the old one in one step. If the old one is a link, the file
/// behind it is replaced and the link stays.
pub fn save(home: &Path, seen: Option<&str>, change: &Change) -> Result<Found, Refused> {
    let path = person_file(home);
    let found = read(&path)?;
    if found.version.as_deref() != seen {
        return Err(Refused::Changed);
    }
    let text = config::change(&found.text, change).map_err(Refused::File)?;
    if text == found.text {
        return Ok(found);
    }
    let target = match found.version {
        Some(_) => std::fs::canonicalize(&path)?,
        None => {
            prepare(home)?;
            path.clone()
        }
    };
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
    };
    let dir = open(dir, OFlags::RDONLY | OFlags::DIRECTORY)?;
    let own = rustix::process::geteuid().as_raw();
    let mode = match rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        // A link that leads nowhere: someone expects a file elsewhere.
        Ok(_) if seen.is_none() => return Err(io::Error::from(io::ErrorKind::NotFound).into()),
        // Replacing it would silently take it over.
        Ok(old) if old.st_uid != own => {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
        }
        Ok(old) => old.st_mode & 0o777,
        Err(Errno::NOENT) => 0o600,
        Err(error) => return Err(io::Error::from(error).into()),
    };
    replace(&dir, name, mode, &text, seen, || read(&path))?;
    Ok(read(&path)?)
}

/// Put `text` in the place of the file `name` in one step, if `read` still finds the one `seen`.
pub(crate) fn replace(
    dir: &File,
    name: &OsStr,
    mode: u32,
    text: &str,
    seen: Option<&str>,
    read: impl Fn() -> io::Result<Found>,
) -> Result<(), Refused> {
    let remove = || rustix::fs::unlinkat(dir, WAITING, AtFlags::empty());
    // Left behind when a write was interrupted.
    match remove() {
        Ok(()) | Err(Errno::NOENT) => {}
        Err(error) => return Err(io::Error::from(error).into()),
    }
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let new = rustix::fs::openat(dir, WAITING, flags, Mode::from_raw_mode(0o600));
    let mut new = File::from(new.map_err(io::Error::from)?);
    let written = (|| -> Result<(), Refused> {
        new.write_all(text.as_bytes())?;
        new.set_permissions(Permissions::from_mode(mode))?;
        new.sync_all()?;
        // Someone may have used an editor in the meantime.
        if read()?.version.as_deref() != seen {
            return Err(Refused::Changed);
        }
        rustix::fs::renameat(dir, WAITING, dir, name).map_err(io::Error::from)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = remove();
    }
    written?;
    dir.sync_all()?;
    Ok(())
}

/// Create the directories of the file. The home itself must be there.
fn prepare(home: &Path) -> io::Result<()> {
    let file = Path::new(PERSON_FILE);
    let above = file.parent().unwrap_or(file);
    let mut at = home.to_owned();
    for part in above {
        at.push(part);
        match rustix::fs::mkdirat(CWD, &at, Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU32, Ordering};

    use zino_core::config::{Key, Setting};

    use super::*;

    struct Home(PathBuf);

    impl Home {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let next = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("zino-home-{}-{next}", std::process::id());
            let home = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&home);
            fs::create_dir(&home).unwrap();
            Self(fs::canonicalize(home).unwrap())
        }

        fn file(&self) -> PathBuf {
            person_file(&self.0)
        }

        fn with(text: &str) -> Self {
            let home = Self::new();
            fs::create_dir_all(home.file().parent().unwrap()).unwrap();
            fs::write(home.file(), text).unwrap();
            home
        }

        fn save(&self, theme: &str) -> Result<Found, Refused> {
            let seen = read(&self.file()).unwrap().version;
            save(&self.0, seen.as_deref(), &set(theme))
        }

        fn entries(&self) -> usize {
            fs::read_dir(self.file().parent().unwrap()).unwrap().count()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn set(theme: &str) -> Change {
        Change::Set(Setting::named(Key::Theme, theme).unwrap())
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_first_setting_creates_a_private_file() {
        let home = Home::new();
        assert_eq!(read(&home.file()).unwrap(), Found::default());
        let saved = home.save("nord").unwrap();
        assert_eq!(saved.text, "[appearance]\ntheme = \"nord\"\n");
        assert_eq!(read(&home.file()).unwrap(), saved);
        assert_eq!(mode(&home.file()), 0o600);
        assert_eq!(mode(home.file().parent().unwrap()), 0o700);
        assert_eq!(home.entries(), 1);
    }

    #[test]
    fn a_change_keeps_the_text_and_the_mode() {
        let home = Home::with("# mine\n[appearance]\ntheme = \"dark\" # quiet\nown = 1\n");
        fs::set_permissions(home.file(), Permissions::from_mode(0o640)).unwrap();
        // A write that was interrupted before.
        fs::write(home.file().with_file_name(WAITING), "half").unwrap();
        home.save("nord").unwrap();
        let text = fs::read_to_string(home.file()).unwrap();
        assert_eq!(
            text,
            "# mine\n[appearance]\ntheme = \"nord\" # quiet\nown = 1\n"
        );
        assert_eq!(mode(&home.file()), 0o640);
        assert_eq!(home.entries(), 1);
    }

    #[test]
    fn a_file_that_changed_meanwhile_stays() {
        let home = Home::with("");
        let seen = read(&home.file()).unwrap().version;
        fs::write(home.file(), "# by hand\n").unwrap();
        for seen in [seen.as_deref(), None] {
            let refused = save(&home.0, seen, &set("nord"));
            assert!(matches!(refused, Err(Refused::Changed)));
        }
        // Also one that is gone.
        fs::remove_file(home.file()).unwrap();
        let refused = save(&home.0, seen.as_deref(), &set("nord"));
        assert!(matches!(refused, Err(Refused::Changed)));
        assert!(!home.file().exists());
    }

    #[test]
    fn a_link_to_other_dotfiles_stays_a_link() {
        let home = Home::with("");
        let real = home.0.join("dotfiles.toml");
        fs::rename(home.file(), &real).unwrap();
        symlink(&real, home.file()).unwrap();
        home.save("nord").unwrap();
        assert!(fs::symlink_metadata(home.file()).unwrap().is_symlink());
        assert!(fs::read_to_string(&real).unwrap().contains("nord"));

        // One that leads nowhere is not replaced.
        fs::remove_file(&real).unwrap();
        assert!(matches!(home.save("nord"), Err(Refused::Io(_))));
        assert!(fs::symlink_metadata(home.file()).unwrap().is_symlink());
    }

    #[test]
    fn what_is_no_plain_file_is_not_read() {
        let home = Home::with("");
        let open_here = File::open(home.file()).unwrap();
        fs::remove_file(home.file()).unwrap();
        fs::create_dir(home.file()).unwrap();
        assert!(read(&home.file()).is_err());
        fs::remove_dir(home.file()).unwrap();
        // It would wait for somebody who writes.
        let mode = Mode::from_raw_mode(0o600);
        rustix::fs::mkfifoat(CWD, home.file(), mode).unwrap();
        assert!(read(&home.file()).is_err());
        fs::remove_file(home.file()).unwrap();
        // A descriptor of this process.
        use std::os::fd::AsRawFd;
        symlink(
            format!("/proc/self/fd/{}", open_here.as_raw_fd()),
            home.file(),
        )
        .unwrap();
        assert!(read(&home.file()).is_err());
        fs::remove_file(home.file()).unwrap();
        fs::write(home.file(), b"\xff").unwrap();
        assert!(read(&home.file()).is_err());
        fs::write(home.file(), "#".repeat(2 * MAX_SIZE)).unwrap();
        assert_eq!(read(&home.file()).unwrap().text.len(), MAX_SIZE + 1);
    }

    #[test]
    fn a_missing_home_is_not_created() {
        let home = Home::new();
        fs::remove_dir(&home.0).unwrap();
        assert!(matches!(home.save("nord"), Err(Refused::Io(_))));
        assert!(!home.0.exists());
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        let home = Home::with("[appearance\n");
        let refused = home.save("nord");
        assert!(matches!(refused, Err(Refused::File(Unchangeable::Broken))));
        assert_eq!(fs::read_to_string(home.file()).unwrap(), "[appearance\n");
        assert_eq!(home.entries(), 1);
    }
}
