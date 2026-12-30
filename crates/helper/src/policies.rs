//! Zino's file with the policies for sanoid (ADR 0032).

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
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
    let replace = move || {
        shares::replace(path, text.as_deref())?;
        let Some(dir) = path.parent().filter(|_| text.is_none()) else {
            return Ok(());
        };
        match fs::remove_dir(dir) {
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
            other => other,
        }
    };
    matches!(tokio::task::spawn_blocking(replace).await, Ok(Ok(())))
}
