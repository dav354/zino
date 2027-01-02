//! Files that an installed service keeps for itself in its state directory.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

/// The whole file, or `None` without one. More than `max` bytes are an error.
pub fn load(path: &Path, max: u64) -> io::Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut text = Vec::new();
    file.take(max + 1).read_to_end(&mut text)?;
    match text.len() as u64 > max {
        true => Err(io::Error::other("the file is too large")),
        false => Ok(Some(text)),
    }
}

/// Replace the file at once, so that a crash leaves the former or the new one.
pub fn save(path: &Path, text: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let written = write(&new, text).and_then(|()| fs::rename(&new, path));
    if written.is_err() {
        // On a full disk its beginning would only take more space.
        let _ = fs::remove_file(&new);
    }
    written
}

fn write(path: &Path, text: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(text)?;
    file.sync_all()
}
