//! Zino's file with the policies for sanoid (ADR 0032).

use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

use super::shares;
use zino_core::query::{Run, SANOID};
use zino_system::host;

/// Whether sanoid takes these policies. It reads a private copy and changes nothing.
pub(super) async fn accepted(base: &Path, text: String) -> bool {
    let dir = base.join("sanoid");
    let prepare = {
        let dir = dir.clone();
        move || {
            // Left behind by a helper that was killed.
            let _ = fs::remove_dir_all(&dir);
            DirBuilder::new().mode(0o700).create(&dir)?;
            fs::write(dir.join("sanoid.conf"), text)
        }
    };
    let prepared = tokio::task::spawn_blocking(prepare).await;
    let accepted = match prepared {
        Ok(Ok(())) => {
            let place = |name: &str| dir.join(name).to_string_lossy().into_owned();
            let (cache, run) = (place("cache"), place("run"));
            let args = [
                "--configdir",
                &dir.to_string_lossy(),
                "--cache-dir",
                &cache,
                "--run-dir",
                &run,
                "--readonly",
                "--take-snapshots",
                "--prune-snapshots",
            ];
            let run = host::run(Path::new(SANOID), &args, host::MAX_OUTPUT, host::TIMEOUT).await;
            matches!(run, Run::Success { .. })
        }
        _ => false,
    };
    let _ = tokio::task::spawn_blocking(move || fs::remove_dir_all(dir)).await;
    accepted
}

/// Replace the file in one step. Without policies its directory goes too, if nothing else is there.
pub(super) async fn replace(path: &'static Path, text: Option<String>) -> bool {
    let replace = move || replace_now(path, text.as_deref());
    matches!(tokio::task::spawn_blocking(replace).await, Ok(Ok(())))
}

fn replace_now(path: &Path, text: Option<&str>) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    // Debian's package of sanoid has no directory for its configuration.
    if let (Some(above), Some(_)) = (dir.parent(), text) {
        match DirBuilder::new().mode(0o755).create(above) {
            Ok(()) => fs::set_permissions(above, Permissions::from_mode(0o755))?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    if text.is_none() && !dir.try_exists()? {
        return Ok(());
    }
    shares::replace(path, text)?;
    if text.is_some() {
        return Ok(());
    }
    match fs::remove_dir(dir) {
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_comes_with_its_directories_and_leaves_only_what_is_foreign() {
        let base = std::env::temp_dir().join(format!("zino-policies-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let path = base.join("sanoid/zino/sanoid.conf");
        let dir = path.parent().unwrap();

        // Nothing to remove creates nothing.
        replace_now(&path, None).unwrap();
        assert!(!base.join("sanoid").exists());

        replace_now(&path, Some("first")).unwrap();
        replace_now(&path, Some("second")).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        for made in [dir, dir.parent().unwrap()] {
            let mode = fs::metadata(made).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }

        fs::write(dir.join("notes"), "").unwrap();
        replace_now(&path, None).unwrap();
        assert!(!path.exists() && dir.join("notes").exists());
        fs::remove_file(dir.join("notes")).unwrap();
        replace_now(&path, None).unwrap();
        assert!(!dir.exists() && dir.parent().unwrap().exists());
        fs::remove_dir_all(base).unwrap();
    }
}
