//! The one address outside this host under which a reverse proxy offers Zino.

use std::num::NonZeroU16;
use std::str::FromStr;

/// An `https://` address as browsers write it in `Host` and `Origin`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin(String);

impl Origin {
    /// The name with its port, unless that is 443.
    pub(crate) fn host(&self) -> &str {
        &self.0
    }
}

impl FromStr for Origin {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let host = text.strip_prefix("https://").ok_or(())?;
        let (name, port) = match host.split_once(':') {
            Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => {
                (name, port.parse::<NonZeroU16>().map_err(|_| ())?.get())
            }
            Some(_) => return Err(()),
            None => (host, 443),
        };
        let known = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_');
        if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) || !name.bytes().all(known) {
            return Err(());
        }
        let name = name.to_ascii_lowercase();
        Ok(Self(match port {
            443 => name,
            port => format!("{name}:{port}"),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_is_kept_as_browsers_write_it() {
        for (text, host) in [
            ("https://nas.example", "nas.example"),
            ("https://NAS.example:443", "nas.example"),
            ("https://nas:8443", "nas:8443"),
            ("https://192.0.2.7", "192.0.2.7"),
        ] {
            assert_eq!(text.parse::<Origin>().unwrap().host(), host);
        }
    }

    #[test]
    fn anything_but_one_https_address_is_refused() {
        for text in [
            "",
            "nas.example",
            "http://nas.example",
            "https://",
            "https://:443",
            "https://nas.example/",
            "https://nas.example/zino",
            "https://nas.example?x",
            "https://nas.example#x",
            "https://alice@nas.example",
            "https://nas.example:",
            "https://nas.example:0",
            "https://nas.example:65536",
            "https://nas.example:+1",
            "https://nas.example:1:2",
            "https://*.example",
            "https://a b",
            "https://näs.example",
        ] {
            assert_eq!(text.parse::<Origin>(), Err(()), "{text}");
        }
    }
}
