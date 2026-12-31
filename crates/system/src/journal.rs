//! Write structured entries into the system journal.

use std::io;
use std::os::unix::net::UnixDatagram;
use std::path::Path;

use zino_core::record;

const SOCKET: &str = "/run/systemd/journal/socket";

/// Whether systemd started this process with its output in the journal. Only then can journald
/// tell an entry of Zino from one of another program.
pub fn attributed() -> bool {
    std::env::var_os("JOURNAL_STREAM").is_some()
}

/// Send one entry. It never waits for a journal that is stuck.
pub fn send(fields: &[(&str, String)]) -> io::Result<()> {
    send_to(Path::new(SOCKET), fields)
}

fn send_to(socket: &Path, fields: &[(&str, String)]) -> io::Result<()> {
    let sender = UnixDatagram::unbound()?;
    sender.set_nonblocking(true)?;
    sender.send_to(&record::datagram(fields), socket)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_arrives_whole_or_fails() {
        let dir = std::env::temp_dir().join(format!("zino-journal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("socket");
        let fields = [("MESSAGE", "one\ntwo".to_owned())];
        assert!(send_to(&socket, &fields).is_err());
        let journal = UnixDatagram::bind(&socket).unwrap();
        send_to(&socket, &fields).unwrap();
        let mut got = [0; 64];
        let length = journal.recv(&mut got).unwrap();
        assert_eq!(got[..length], record::datagram(&fields));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
