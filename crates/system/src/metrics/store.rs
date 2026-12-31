//! The file that keeps the history of an installed service (ADR 0037).

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use super::history::{History, Saved};

/// Twice the size of a full history with long numbers.
const MAX_FILE: u64 = 32 << 20;

/// `None` without a file.
pub(super) fn load(path: &Path) -> io::Result<Option<History>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut text = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut text)?;
    if text.len() as u64 > MAX_FILE {
        return Err(io::Error::other("the file is too large"));
    }
    let saved: Saved = serde_json::from_slice(&text)?;
    let foreign = || io::Error::other("another version wrote the file");
    History::restored(saved).ok_or_else(foreign).map(Some)
}

/// Replace the file at once, so that a crash leaves the former or the new one.
pub(super) fn save(path: &Path, saved: &Saved) -> io::Result<()> {
    let new = path.with_extension("new");
    let written = write(&new, saved).and_then(|()| fs::rename(&new, path));
    if written.is_err() {
        // On a full disk its beginning would only take more space.
        let _ = fs::remove_file(&new);
    }
    written
}

fn write(path: &Path, saved: &Saved) -> io::Result<()> {
    let text = serde_json::to_vec(saved)?;
    let mut file = File::create(path)?;
    file.write_all(&text)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::super::history::Range;
    use super::*;

    /// A multiple of every step.
    const START: u64 = 21600 * 7 * 12000;

    fn directory(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("zino-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_full_history_fits_and_comes_back() {
        let dir = directory("full-history");
        let path = dir.join("history.json");
        assert!(load(&path).unwrap().is_none(), "no file yet");
        let mut history = History::default();
        for range in Range::ALL {
            for step in 0..120 {
                let at = START + step * range.step();
                let value = 1.234_567_9e-12 * (step + 1) as f64;
                history.record(
                    at,
                    (0..256).map(|i| (format!("written:disk-{i:04}"), value)),
                );
            }
        }
        save(&path, &history.saved()).unwrap();
        assert!(fs::metadata(&path).unwrap().len() < MAX_FILE / 2);
        let loaded = load(&path).unwrap().unwrap();
        let report = |h: &History| h.report(Range::Month, START, |_| true);
        assert_eq!(report(&loaded), report(&history));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no second file");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_damaged_or_foreign_file_is_an_error_and_can_be_replaced() {
        let dir = directory("bad-history");
        let path = dir.join("history.json");
        let good = serde_json::to_string(&History::default().saved()).unwrap();
        for text in [
            "",
            "{}",
            &good[..good.len() - 1],
            &format!("{good}{good}"),
            &good.replace(":1,", ":2,"),
        ] {
            fs::write(&path, text).unwrap();
            assert!(load(&path).is_err(), "{text}");
        }
        File::create(&path).unwrap().set_len(MAX_FILE + 1).unwrap();
        let large = load(&path).err().unwrap().to_string();
        assert_eq!(large, "the file is too large");
        save(&path, &History::default().saved()).unwrap();
        assert!(load(&path).unwrap().is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_save_keeps_the_former_file() {
        let dir = directory("kept-history");
        let path = dir.join("history.json");
        save(&path, &History::default().saved()).unwrap();
        // The second file cannot be opened.
        fs::create_dir(dir.join("history.new")).unwrap();
        assert!(save(&path, &History::default().saved()).is_err());
        assert!(load(&path).unwrap().is_some());
        fs::remove_dir_all(&dir).unwrap();
    }
}
