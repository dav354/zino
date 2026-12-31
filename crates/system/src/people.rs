//! The settings of people without a Linux account: a file each in the state directory of `serve`,
//! which writes it itself (ADR 0052).

use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use rustix::fs::{CWD, Dir, Mode, OFlags};
use rustix::io::Errno;

use zino_core::config::{self, Change};
use zino_core::reason::Reason;

use crate::settings::{Found, Refused, content, replace};

/// With 64 KiB for each file they never take more than 64 MiB, however many accounts a provider has.
pub const LIMIT: usize = 1000;

/// One at a time, or two could take the last place.
static WRITING: Mutex<()> = Mutex::new(());

const ENTRY: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::NOCTTY)
    .union(OFlags::CLOEXEC);

fn directory(at: &Path) -> io::Result<File> {
    let flags = ENTRY.union(OFlags::DIRECTORY);
    Ok(rustix::fs::openat(CWD, at, flags, Mode::empty())?.into())
}

fn entry(directory: &File, name: &str) -> io::Result<Found> {
    let file = rustix::fs::openat(directory, name, ENTRY, Mode::empty());
    content(file.map(File::from).map_err(io::Error::from))
}

/// Whether nobody else can get a file.
fn full(directory: &File) -> io::Result<bool> {
    let mut files = 0;
    for entry in Dir::read_from(directory)? {
        files += usize::from(entry?.file_name().to_bytes().ends_with(b".toml"));
    }
    Ok(files >= LIMIT)
}

/// Read the file `name` in `at`. Without one, say whether there is still room for it.
pub fn read(at: &Path, name: &str) -> Result<Found, Reason> {
    let directory = match directory(at) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Found::default()),
        directory => directory.map_err(Refused::Io)?,
    };
    let found = entry(&directory, name).map_err(Refused::Io)?;
    match found.version.is_none() && full(&directory).map_err(Refused::Io)? {
        true => Err(Reason::SettingsFull),
        false => Ok(found),
    }
}

/// Change one key in the file `name`, if it is still the one that was `seen`.
pub fn save(at: &Path, name: &str, seen: Option<&str>, change: &Change) -> Result<Found, Reason> {
    let _turn = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let found = read(at, name)?;
    if found.version.as_deref() != seen {
        return Err(Reason::Stale);
    }
    let text = config::change(&found.text, change).map_err(Refused::File)?;
    if text == found.text {
        return Ok(found);
    }
    match rustix::fs::mkdirat(CWD, at, Mode::from_raw_mode(0o700)) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(error) => return Err(Refused::Io(error.into()).into()),
    }
    let directory = directory(at).map_err(Refused::Io)?;
    let again = || entry(&directory, name);
    replace(&directory, name.as_ref(), 0o600, &text, seen, again)?;
    Ok(again().map_err(Refused::Io)?)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;

    use zino_core::config::{Key, Setting};

    use super::*;

    struct State(PathBuf);

    impl State {
        fn new(test: &str) -> Self {
            let name = format!("zino-people-{}-{test}", std::process::id());
            let at = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&at);
            fs::create_dir(&at).unwrap();
            Self(at)
        }

        fn people(&self) -> PathBuf {
            self.0.join("people")
        }

        fn save(&self, name: &str, theme: &str) -> Result<Found, Reason> {
            let seen = read(&self.people(), name)?.version;
            save(&self.people(), name, seen.as_deref(), &set(theme))
        }
    }

    impl Drop for State {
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
    fn files_are_private_and_change_in_one_step() {
        let state = State::new("private");
        assert_eq!(read(&state.people(), "a.toml"), Ok(Found::default()));
        // Reading creates nothing.
        assert!(!state.people().exists());
        state.save("a.toml", "nord").unwrap();
        let file = state.people().join("a.toml");
        assert_eq!((mode(&state.people()), mode(&file)), (0o700, 0o600));
        let text = "# mine\n[appearance]\ntheme = \"nord\"\n";
        fs::write(&file, text).unwrap();
        let saved = state.save("a.toml", "dark").unwrap();
        assert_eq!(saved.text, text.replace("nord", "dark"));
        assert_eq!(fs::read_dir(state.people()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_that_changed_meanwhile_stays() {
        let state = State::new("changed");
        let seen = state.save("a.toml", "nord").unwrap().version;
        let file = state.people().join("a.toml");
        fs::write(&file, "# by hand\n").unwrap();
        for seen in [seen.as_deref(), None] {
            let refused = save(&state.people(), "a.toml", seen, &set("dark"));
            assert_eq!(refused, Err(Reason::Stale));
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), "# by hand\n");
    }

    #[test]
    fn no_link_is_followed() {
        let state = State::new("links");
        let elsewhere = state.0.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("a.toml"), "").unwrap();
        symlink(&elsewhere, state.people()).unwrap();
        let refused = Err(Reason::SettingsUnreachable);
        assert_eq!(state.save("a.toml", "nord"), refused);
        fs::remove_file(state.people()).unwrap();
        fs::create_dir(state.people()).unwrap();
        symlink(elsewhere.join("a.toml"), state.people().join("a.toml")).unwrap();
        assert_eq!(state.save("a.toml", "nord"), refused);
        assert_eq!(fs::read_to_string(elsewhere.join("a.toml")).unwrap(), "");
    }

    #[test]
    fn a_damaged_file_is_left_alone() {
        let state = State::new("damaged");
        fs::create_dir(state.people()).unwrap();
        let file = state.people().join("a.toml");
        fs::write(&file, "[appearance\n").unwrap();
        assert_eq!(state.save("a.toml", "nord"), Err(Reason::SettingsUnclear));
        assert_eq!(fs::read_to_string(&file).unwrap(), "[appearance\n");
    }

    #[test]
    fn the_number_of_files_has_a_limit() {
        let state = State::new("limit");
        fs::create_dir(state.people()).unwrap();
        for number in 0..LIMIT - 1 {
            fs::write(state.people().join(format!("{number}.toml")), "").unwrap();
        }
        state.save("last.toml", "nord").unwrap();
        assert_eq!(state.save("more.toml", "nord"), Err(Reason::SettingsFull));
        assert!(!state.people().join("more.toml").exists());
        // Who has one can go on.
        state.save("last.toml", "dark").unwrap();
    }
}
