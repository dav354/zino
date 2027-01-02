//! Secrets that systemd hands to a service with `LoadCredential=`.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use zino_core::secret::Wiped;

/// No secret of a client is longer.
const MAX_SIZE: usize = 4096;

/// Where systemd puts them, if it does.
pub fn directory() -> Option<PathBuf> {
    std::env::var_os("CREDENTIALS_DIRECTORY").map(PathBuf::from)
}

/// Read a secret where it is used, so that it does not stay in memory. A line break at its end
/// comes from an editor. The caller has checked that `name` is no path.
pub fn read(directory: &Path, name: &str) -> io::Result<Wiped> {
    let mut secret = Wiped::with_capacity(MAX_SIZE + 1);
    let file = File::open(directory.join(name))?;
    file.take(MAX_SIZE as u64 + 1).read_to_end(&mut secret.0)?;
    while secret.0.ends_with(b"\n") || secret.0.ends_with(b"\r") {
        secret.0.pop();
    }
    match secret.0.len() {
        0 => Err(io::Error::other("it is empty")),
        length if length > MAX_SIZE => Err(io::Error::other("it is too long")),
        _ => Ok(secret),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_a_short_file_with_something_in_it() {
        let dir = std::env::temp_dir().join(format!("zino-credential-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let read = |text: &str| {
            std::fs::write(dir.join("oidc"), text).unwrap();
            read(&dir, "oidc").map(|secret| secret.0.clone()).ok()
        };
        assert_eq!(read("open sesame\n").unwrap(), b"open sesame");
        assert_eq!(read("a\r\n").unwrap(), b"a");
        assert_eq!(read(&"a".repeat(MAX_SIZE)).unwrap().len(), MAX_SIZE);
        assert_eq!(read(&"a".repeat(MAX_SIZE + 1)), None);
        assert_eq!(read("\n"), None);
        assert!(super::read(&dir, "other").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
