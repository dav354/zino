//! HTTPS requests through the `curl` of the host, with its certificates and updates (ADR 0054).
//!
//! Everything, also a secret, reaches `curl` through its standard input and never as an argument.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use zino_core::secret::Wiped;

use crate::host::command;

pub const CURL: &str = "/usr/bin/curl";
/// The first argument keeps `curl` from reading a file of its own.
const ARGS: [&str; 3] = ["-q", "--config", "-"];
/// No answer that Zino asks for is longer.
const MAX_ANSWER: usize = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);
/// `curl` ends by itself before.
const LATEST: Duration = Duration::from_secs(12);
/// The same for every request. It follows no redirect.
const FIXED: &str = "silent
globoff
proto = \"=https\"
connect-timeout = 5
header = \"Accept: application/json\"
output = \"-\"
write-out = \"\\n%{http_code}\"
";

#[derive(Default)]
pub struct Request<'a> {
    pub address: &'a str,
    /// Name and password for the header, neither with a colon.
    pub user: Option<[&'a str; 2]>,
    /// The body of a `POST`.
    pub body: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unanswered {
    /// `curl` is not installed.
    Missing,
    /// The request has a line break or another control character.
    Refused,
    TimedOut,
    TooLong,
    /// The exit code of `curl`; its manual says what it means.
    Curl(i32),
    Failed,
}

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing => "curl is not installed",
            Self::Refused => "the request has a control character",
            Self::TimedOut | Self::Curl(28) => "no answer in time",
            Self::TooLong => "the answer is too long",
            Self::Curl(6) => "its name is unknown",
            Self::Curl(7) => "no connection",
            Self::Curl(35 | 60) => "its certificate or TLS is not accepted",
            Self::Curl(code) => return write!(f, "curl ended with code {code}"),
            Self::Failed => "curl did not run",
        })
    }
}

/// The configuration that `curl` reads, or nothing if a value could begin another line.
fn configuration(request: &Request<'_>) -> Option<Wiped> {
    let mut text = Wiped::with_capacity(16 * 1024);
    let parts = [Some(request.address), request.body];
    let user = request.user.map(|user| user.join(":"));
    let user = user.map(|user| Wiped(user.into_bytes()));
    let most: usize = parts.iter().flatten().map(|part| part.len()).sum();
    let most = most + user.as_ref().map_or(0, |user| user.0.len());
    // Growing would leave a copy of the secret behind.
    if FIXED.len() + 2 * most + 128 > text.0.capacity() {
        text = Wiped::with_capacity(FIXED.len() + 2 * most + 128);
    }
    text.0.extend_from_slice(FIXED.as_bytes());
    let mut line = |name: &str, value: &[u8]| {
        text.0.extend_from_slice(name.as_bytes());
        text.0.extend_from_slice(b" = \"");
        for &byte in value {
            if byte.is_ascii_control() {
                return None;
            }
            if matches!(byte, b'"' | b'\\') {
                text.0.push(b'\\');
            }
            text.0.push(byte);
        }
        text.0.extend_from_slice(b"\"\n");
        Some(())
    };
    line("max-time", TIMEOUT.as_secs().to_string().as_bytes())?;
    line("url", request.address.as_bytes())?;
    if let Some(user) = &user {
        line("user", &user.0)?;
    }
    if let Some(body) = request.body {
        // Not `data`, which reads a file after an `@`.
        line("data-raw", body.as_bytes())?;
    }
    Some(text)
}

/// Send one request with `program`, which is [`CURL`] except in tests.
pub async fn fetch(program: &Path, request: &Request<'_>) -> Result<Answer, Unanswered> {
    let configuration = configuration(request).ok_or(Unanswered::Refused)?;
    let work = async {
        let mut command = command(program);
        let command = command
            .args(ARGS)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child =
            command
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| match error.kind() {
                    std::io::ErrorKind::NotFound => Unanswered::Missing,
                    _ => Unanswered::Failed,
                })?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Unanswered::Failed);
        };
        // If curl ends early, its exit code says why.
        let _ = stdin.write_all(&configuration.0).await;
        drop(stdin);
        let mut body = Vec::new();
        let mut stdout = stdout.take(MAX_ANSWER as u64 + 1);
        let read = stdout.read_to_end(&mut body).await;
        read.map_err(|_| Unanswered::Failed)?;
        // Returning kills curl.
        if body.len() > MAX_ANSWER {
            return Err(Unanswered::TooLong);
        }
        match child.wait().await.ok().and_then(|status| status.code()) {
            Some(0) => {}
            Some(code) => return Err(Unanswered::Curl(code)),
            None => return Err(Unanswered::Failed),
        }
        let end = body.iter().rposition(|byte| *byte == b'\n');
        let end = end.ok_or(Unanswered::Failed)?;
        let status = std::str::from_utf8(&body[end + 1..]).ok();
        let status = status.and_then(|text| text.parse().ok());
        let status = status.ok_or(Unanswered::Failed)?;
        body.truncate(end);
        Ok(Answer { status, body })
    };
    // On timeout the child is dropped and killed.
    let done = tokio::time::timeout(LATEST, work).await;
    done.unwrap_or(Err(Unanswered::TimedOut))
}

#[cfg(test)]
mod tests {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::*;

    fn text(request: &Request<'_>) -> Option<String> {
        let text = configuration(request)?;
        Some(String::from_utf8(text.0.clone()).unwrap())
    }

    #[test]
    fn nothing_in_a_value_becomes_an_option() {
        let request = Request {
            address: "https://id.example/token",
            user: Some(["zino", "a\"\\b"]),
            body: Some("@/etc/passwd"),
        };
        let lines = text(&request).unwrap();
        let own = "max-time = \"10\"\nurl = \"https://id.example/token\"\n\
                   user = \"zino:a\\\"\\\\b\"\ndata-raw = \"@/etc/passwd\"\n";
        assert_eq!(lines, format!("{FIXED}{own}"));
        assert!(lines.contains("proto = \"=https\"") && !lines.contains("location"));
        for address in ["https://a\nurl = \"file:///etc/passwd\"", "https://a\0"] {
            let request = Request {
                address,
                ..Request::default()
            };
            assert_eq!(text(&request), None);
        }
    }

    #[test]
    fn a_secret_is_not_copied_by_growing() {
        let long = "\"".repeat(40_000);
        let request = Request {
            address: "https://id.example",
            user: Some(["zino", &long]),
            body: None,
        };
        let whole = configuration(&request).unwrap();
        assert!(whole.0.len() > 80_000 && whole.0.len() <= whole.0.capacity());
        assert!(
            whole.0.capacity() < 100_000,
            "it had this size from the start"
        );
    }

    /// Stands in for `curl` with a script.
    struct Script(PathBuf);

    impl Script {
        fn new(name: &str, body: &str) -> Self {
            let name = format!("zino-fetch-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, Permissions::from_mode(0o700)).unwrap();
            Self(path)
        }

        async fn answer(&self) -> Result<Answer, Unanswered> {
            let request = Request {
                address: "https://id.example",
                ..Request::default()
            };
            loop {
                let answer = fetch(&self.0, &request).await;
                // Another test may be starting a program while this script is still open there.
                if answer != Err(Unanswered::Failed) {
                    return answer;
                }
            }
        }
    }

    impl Drop for Script {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[tokio::test]
    async fn the_last_line_is_the_status() {
        let script = Script::new(
            "ok",
            "while read -r _; do :; done; printf 'one\\ntwo\\n201'",
        );
        let body = b"one\ntwo".to_vec();
        assert_eq!(script.answer().await, Ok(Answer { status: 201, body }));
        let arguments = Script::new(
            "args",
            "while read -r _; do :; done; printf '%s ' \"$@\"; printf '\\n200'",
        );
        assert_eq!(arguments.answer().await.unwrap().body, b"-q --config - ");
    }

    #[tokio::test]
    async fn what_goes_wrong_is_told_apart() {
        let code = Script::new("code", "while read -r _; do :; done; exit 7");
        assert_eq!(code.answer().await, Err(Unanswered::Curl(7)));
        let long = Script::new(
            "long",
            "while read -r _; do :; done; while :; do printf '%01000d' 0; done",
        );
        assert_eq!(long.answer().await, Err(Unanswered::TooLong));
        let request = Request {
            address: "https://id.example",
            ..Request::default()
        };
        let missing = fetch(Path::new("/nonexistent/curl"), &request).await;
        assert_eq!(missing, Err(Unanswered::Missing));
    }
}
