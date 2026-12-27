//! Changes of module parameters, version 6 of the protocol (ADR 0051).

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;
use tokio::time::Instant;

use super::datasets::Caller;
use super::{
    Grants, ParameterOp, ParameterRequest, Payload, Reason, Response, Root, Writing,
    shares::Failure,
};
use zino_core::parameter::change::{self, MAX_CHANGES, OWN_NAME, ParameterPlan, Refused};
use zino_core::parameter::{Module, Value, marked, module};
use zino_core::query::Query;
use zino_core::zpool::ReadError;

/// After this time nothing new starts and the way back begins. It leaves the rest of the 60 seconds
/// that a stopped helper waits for running answers.
pub(super) const BUDGET: Duration = Duration::from_secs(20);
/// `modprobe` skips it: it is hidden and does not end in `.conf`.
const NEW: &CStr = c".zino.conf.new";
/// Longer than any parameter that the kernel shows.
const MAX_SHOWN: u64 = 64 * 1024;

/// The two directories that a change writes to, each opened once.
#[derive(Clone)]
pub struct Places(Arc<Directories>);

struct Directories {
    parameters: OwnedFd,
    configuration: OwnedFd,
    /// Who must own the configuration: root in production.
    owner: u32,
}

fn open(at: &OwnedFd, name: &CStr, flags: OFlags, mode: u32) -> rustix::io::Result<File> {
    // Neither a link nor a pipe leads anywhere else.
    let flags = flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    rustix::fs::openat(at, name, flags, Mode::from_raw_mode(mode)).map(File::from)
}

impl Places {
    pub fn open(parameters: &Path, configuration: &Path, owner: u32) -> Result<Self, Reason> {
        let directory = |path: &Path| {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            rustix::fs::open(path, flags, Mode::empty())
        };
        let parameters = directory(parameters).map_err(|_| Reason::StatusFailed)?;
        let configuration = directory(configuration).map_err(|_| Reason::UnsafeConfiguration)?;
        let stat = rustix::fs::fstat(&configuration).map_err(|_| Reason::UnsafeConfiguration)?;
        if stat.st_uid != owner || stat.st_mode & 0o022 != 0 {
            return Err(Reason::UnsafeConfiguration);
        }
        Ok(Self(Arc::new(Directories {
            parameters,
            configuration,
            owner,
        })))
    }

    /// The names in the directory of the module. No other name is ever opened there.
    fn names(&self) -> io::Result<Vec<CString>> {
        let mut names = Vec::new();
        for entry in Dir::read_from(&self.0.parameters)? {
            let name = entry?.file_name().to_owned();
            if ![c".", c".."].contains(&name.as_c_str()) {
                names.push(name);
            }
        }
        Ok(names)
    }

    fn shown(&self, name: &CStr) -> io::Result<Value> {
        let place = &self.0.parameters;
        let stat = rustix::fs::statat(place, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let mut text = String::new();
        let read = open(place, name, OFlags::RDONLY, 0)
            .map_err(io::Error::from)
            .and_then(|file| file.take(MAX_SHOWN).read_to_string(&mut text));
        Ok(Value {
            name: name.to_string_lossy().into_owned(),
            text: read.is_ok().then_some(text),
            changeable: stat.st_mode & 0o200 != 0,
        })
    }

    /// Every parameter as the module shows it.
    fn values(&self) -> io::Result<Vec<Value>> {
        let names = self.names()?;
        names.iter().map(|name| self.shown(name)).collect()
    }

    /// Give the module one value in one piece.
    pub fn set(&self, name: &str, value: &str) -> io::Result<()> {
        let names = self.names()?.into_iter();
        let mut known = names.filter(|known| known.as_bytes() == name.as_bytes());
        let name = known.next().ok_or(io::ErrorKind::NotFound)?;
        let flags = OFlags::WRONLY | OFlags::TRUNC;
        let mut file = open(&self.0.parameters, &name, flags, 0)?;
        match file.write(value.as_bytes())? {
            all if all == value.len() => Ok(()),
            _ => Err(io::ErrorKind::WriteZero.into()),
        }
    }

    /// Zino's file is missing, or a regular file that only its owner can change.
    fn check(&self) -> Result<(), Reason> {
        let own = CString::new(OWN_NAME).map_err(|_| Reason::UnsafeConfiguration)?;
        let found = rustix::fs::statat(&self.0.configuration, &own, AtFlags::SYMLINK_NOFOLLOW);
        match found {
            Err(Errno::NOENT) => Ok(()),
            Ok(stat)
                if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                    && stat.st_uid == self.0.owner
                    && stat.st_mode & 0o022 == 0 =>
            {
                Ok(())
            }
            _ => Err(Reason::ForeignFile),
        }
    }

    /// Replace Zino's file in one step, or remove it.
    fn replace(&self, text: Option<&str>) -> io::Result<()> {
        let place = &self.0.configuration;
        let own = CString::new(OWN_NAME)?;
        let remove = |name: &CStr| match rustix::fs::unlinkat(place, name, AtFlags::empty()) {
            Err(Errno::NOENT) => Ok(()),
            other => other,
        };
        match text {
            None => remove(&own)?,
            Some(text) => {
                // Left behind by a helper that was killed.
                remove(NEW)?;
                let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL;
                let mut file = open(place, NEW, flags, 0o600)?;
                file.write_all(text.as_bytes())?;
                rustix::fs::fchmod(&file, Mode::from_raw_mode(0o644))?;
                file.sync_all()?;
                rustix::fs::renameat(place, NEW, place, &own)?;
            }
        }
        rustix::fs::fsync(place)?;
        Ok(())
    }
}

/// Work on files away from the other answers. `lock` stays held until it ends, even if nobody
/// waits for it any more.
async fn blocking<T: Send + 'static>(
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

/// Everything about the module as root sees it.
async fn read(root: &impl Root, places: &Places) -> Module {
    let mut files = root.module_files().await;
    let of = places.clone();
    let values = blocking(None, move || of.values()).await;
    files.values = values.map_err(|_| ReadError::Unavailable);
    let meaning = root.read(Query::ParameterMeanings).await;
    let counting = root.read(Query::ParameterOptions).await;
    module(files, &meaning, &counting)
}

/// Give the module one value, away from the other answers.
pub(super) async fn write(places: &Places, name: String, value: String, lock: &Writing) -> bool {
    let places = places.clone();
    let set = move || places.set(&name, &value);
    blocking(Some(lock), set).await.is_ok()
}

async fn replace(places: &Places, text: Option<String>, lock: &Writing) -> bool {
    let places = places.clone();
    let replace = move || places.replace(text.as_deref());
    blocking(Some(lock), replace).await.is_ok()
}

async fn change(root: &impl Root, plan: &ParameterPlan, caller: Caller<'_>) -> Result<(), Failure> {
    // A name that occurs twice would be shown once and written twice.
    let changes = plan.changes().ok_or(Reason::BadRequest)?;
    if !(1..=MAX_CHANGES).contains(&changes.len()) {
        return Err(Reason::BadRequest.into());
    }
    let places = root.module_places()?;
    places.check()?;
    match ParameterPlan::inspect(&read(root, &places).await, &changes) {
        Ok(current) if current == *plan => {}
        Err(Refused::Read(_)) => return Err(Reason::StatusFailed.into()),
        Err(Refused::Foreign) => return Err(Reason::ForeignFile.into()),
        Err(Refused::BootsFromZfs) => return Err(Reason::BootsFromZfs.into()),
        Err(Refused::Wanted { .. }) => return Err(Reason::NotAllowed.into()),
        Ok(_) | Err(Refused::Unchanged) => return Err(Reason::Stale.into()),
    }
    let lock = caller.ready()?;
    let started = Instant::now();
    let late = || started.elapsed() >= BUDGET;
    let (mut tried, mut refused) = (Vec::new(), Vec::new());
    for step in plan.running() {
        if late() {
            break;
        }
        let value = step.value.clone().unwrap_or_default();
        tried.push(step);
        let written = root
            .write_parameter(&places, step.name.clone(), value.clone(), lock)
            .await;
        let (of, name) = (places.clone(), step.name.clone());
        let shown = blocking(None, move || of.shown(&CString::new(name)?)).await;
        let shown = shown.ok().and_then(|shown| shown.text);
        let took = shown.is_some_and(|text| marked(text.trim()) == value);
        if !(written && took) {
            refused.push(format!("{}={value}", step.name));
            break;
        }
    }
    if refused.is_empty() && late() {
        refused.push(format!(
            "all, because the module took longer than {} seconds",
            BUDGET.as_secs()
        ));
    }
    // The file changes only after every trial has passed.
    let saves = refused.is_empty() && plan.before != plan.after;
    if saves {
        if replace(&places, change::write(&plan.after), lock).await {
            let now = read(root, &places).await;
            let why = match now.saved {
                Some(_) => "modprobe does not say what counts now",
                None => "modprobe reads another value",
            };
            let unlike = plan.unlike(&now).into_iter();
            refused.extend(unlike.map(|name| format!("{name}, because {why}")));
        } else {
            refused.push("all, because the file could not be written".into());
        }
    }
    if refused.is_empty() {
        return Ok(());
    }
    if saves {
        replace(&places, change::write(&plan.before), lock).await;
    }
    for step in tried.into_iter().rev() {
        for value in plan.former(step) {
            root.write_parameter(&places, step.name.clone(), value, lock)
                .await;
        }
    }
    // The reading decides, not the results.
    let reason = match plan.restored(&read(root, &places).await) {
        true => Reason::ParametersRefused,
        false => Reason::ParametersNotRestored,
    };
    Err(Failure { reason, refused })
}

pub(super) async fn parameters(
    root: &impl Root,
    read_only: bool,
    grants: &Grants,
    request: ParameterRequest,
    caller: Caller<'_>,
) -> Response {
    if !grants.parameters() {
        return Response::refused(Reason::ParametersNotGranted);
    }
    if read_only {
        return Response::refused(Reason::ReadOnly);
    }
    match request.op {
        ParameterOp::MayChange => Response::done(Payload::None),
        ParameterOp::Change(plan) => change(root, &plan, caller).await.into(),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    use rustix::fs::{CWD, FileType};

    use super::*;
    use crate::WriteLock;

    /// An empty directory for the parameters and one for the configuration.
    fn directories(name: &str) -> (PathBuf, [PathBuf; 2]) {
        let base = std::env::temp_dir().join(format!("zino-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let parts = ["parameters", "modprobe.d"].map(|part| base.join(part));
        for part in &parts {
            std::fs::create_dir_all(part).unwrap();
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            std::fs::set_permissions(part, mode).unwrap();
        }
        (base, parts)
    }

    fn open_as_owner(parameters: &Path, configuration: &Path) -> Result<Places, Reason> {
        let owner = rustix::process::geteuid().as_raw();
        Places::open(parameters, configuration, owner)
    }

    #[test]
    fn only_real_directories_are_opened() {
        let (base, [parameters, configuration]) = directories("places");
        assert!(open_as_owner(&parameters, &configuration).is_ok());
        let (link, file) = (base.join("link"), base.join("file"));
        symlink(&configuration, &link).unwrap();
        std::fs::write(&file, "").unwrap();
        for other in [&link, &file] {
            let result = open_as_owner(&parameters, other).err();
            assert_eq!(result, Some(Reason::UnsafeConfiguration), "{other:?}");
            let result = open_as_owner(other, &configuration).err();
            assert_eq!(result, Some(Reason::StatusFailed), "{other:?}");
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[tokio::test]
    async fn a_value_is_written_whole_or_not_at_all() {
        let (base, [parameters, configuration]) = directories("values");
        let places = open_as_owner(&parameters, &configuration).unwrap();
        // The kernel shows up to a page.
        let longest = "x".repeat(4096);
        std::fs::write(parameters.join("a"), &longest).unwrap();
        assert_eq!(places.shown(c"a").unwrap().text, Some(longest));

        let lock = WriteLock::alone().acquire().ok().unwrap();
        assert!(write(&places, "a".into(), "5".into(), &lock).await);
        assert_eq!(std::fs::read_to_string(parameters.join("a")).unwrap(), "5");
        assert!(!write(&places, "b".into(), "5".into(), &lock).await);

        // A pipe does not hold up the helper, and one that is full takes only a part.
        let pipe = parameters.join("pipe");
        rustix::fs::mknodat(CWD, &pipe, FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
        assert_eq!(places.shown(c"pipe").unwrap().text, Some(String::new()));
        assert!(places.set("pipe", "5").is_err(), "nobody reads it");
        let _reader = open(&places.0.parameters, c"pipe", OFlags::RDONLY, 0).unwrap();
        let error = places.set("pipe", &"x".repeat(2 << 20)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
