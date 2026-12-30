//! What `zino support` reads besides the inventory: units, their options and their log.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::redact::{Kind, Redactor};
use crate::zpool::{Capture, ReadError};

/// Longer lines of a log say nothing more.
const LINE: usize = 500;

/// A unit as `systemctl show` describes it, by property.
pub type Unit = BTreeMap<String, String>;

/// The units in the order in which they were asked for.
pub fn units(capture: Capture<'_>) -> Result<Vec<Unit>, ReadError> {
    let (text, _) = capture.complete()?;
    let text = std::str::from_utf8(text).map_err(|_| ReadError::InvalidOutput)?;
    let unit = |block: &str| {
        let properties = block.lines().filter_map(|line| line.split_once('='));
        let owned = properties.map(|(name, value)| (name.to_owned(), value.to_owned()));
        owned.collect::<Unit>()
    };
    let units: Vec<_> = text.split("\n\n").map(unit).collect();
    match units.iter().all(|unit| unit.contains_key("Id")) {
        true => Ok(units),
        false => Err(ReadError::InvalidOutput),
    }
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "__REALTIME_TIMESTAMP")]
    time: String,
    #[serde(rename = "MESSAGE", default)]
    message: serde_json::Value,
}

/// Lines of `journalctl -o json` with their time in microseconds. One that is no text is left out.
pub fn journal(capture: Capture<'_>) -> Result<Vec<(u64, String)>, ReadError> {
    let (text, _) = capture.complete()?;
    let text = std::str::from_utf8(text).map_err(|_| ReadError::InvalidOutput)?;
    let mut lines = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let line: Line = serde_json::from_str(line).map_err(|_| ReadError::InvalidOutput)?;
        let time = line.time.parse().map_err(|_| ReadError::InvalidOutput)?;
        if let Some(message) = line.message.as_str() {
            lines.push((time, message.chars().take(LINE).collect()));
        }
    }
    Ok(lines)
}

/// The value of `name` in a file such as `/etc/default/zino`. The last one counts.
pub fn setting<'a>(file: &'a str, name: &str) -> Option<&'a str> {
    let mut values = file.lines().filter_map(|line| {
        let value = line.trim_start().strip_prefix(name)?;
        value.strip_prefix('=')
    });
    values.next_back().map(str::trim)
}

/// The options of a command, without the names among them. What Zino does not know could be
/// anything, so only the form of an option is shown.
pub fn options(value: &str, names: &mut Redactor) -> String {
    let mut shown = Vec::new();
    let mut before = String::new();
    for word in words(value) {
        let option = |text: &str| {
            let name = text.strip_prefix("--");
            name.is_some_and(|name| {
                !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
            })
        };
        shown.push(match (before.as_str(), word.split_once('=')) {
            _ if option(&word) => word.clone(),
            ("--datasets", _) => names.dataset(&word),
            ("--user", _) => names.name(Kind::Person, &word),
            ("--origin", _) => names.text(&word),
            ("--port", _) if word.bytes().all(|b| b.is_ascii_digit()) => word.clone(),
            (_, Some((name, value))) if option(name) => {
                format!("{name}={}", names.name(Kind::Id, value))
            }
            _ => names.name(Kind::Id, &word),
        });
        before = word;
    }
    shown.join(" ")
}

/// Split at spaces outside of quotes, as systemd does.
fn words(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in value.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(stdout: &str) -> Capture<'_> {
        Capture::Success {
            stdout: stdout.as_bytes(),
            stderr: b"",
        }
    }

    #[test]
    fn options_show_their_form_and_no_name() {
        for (value, shown) in [
            (
                r#"--datasets tank/media --datasets "backup/my data" --shares"#,
                "--datasets pool1/data1 --datasets pool2/data2 --shares",
            ),
            ("--origin https://nas.example.org", "--origin https://host1"),
            ("--user zino --port 8080", "--user zino --port 8080"),
            // What a helper refuses is the reason for the report.
            (
                "--datasets=tank --share tank -x",
                "--datasets=id1 --share id1 id2",
            ),
            ("--datasets 'tank", "--datasets pool1"),
            ("  ", ""),
        ] {
            assert_eq!(options(value, &mut Redactor::new(false)), shown, "{value}");
        }
    }

    #[test]
    fn the_last_setting_counts_and_a_comment_does_not() {
        let file = "# HELPER_OPTIONS=--a\nHELPER_OPTIONS=--b\n HELPER_OPTIONS=--c \nHELPER_OPTIONS_X=--d\n";
        assert_eq!(setting(file, "HELPER_OPTIONS"), Some("--c"));
        assert_eq!(setting(file, "SERVE_OPTIONS"), None);
    }

    #[test]
    fn units_and_lines_are_read_as_a_whole_or_not_at_all() {
        let two = units(output("Id=a.service\nResult=success\n\nId=b.socket\n")).unwrap();
        assert_eq!(two[0]["Result"], "success");
        assert_eq!(two[1]["Id"], "b.socket");
        assert_eq!(units(output("")), Err(ReadError::InvalidOutput));

        let line =
            |message: &str| format!(r#"{{"__REALTIME_TIMESTAMP":"5","MESSAGE":{message}}}"#) + "\n";
        let long = format!("{:?}", "é".repeat(900));
        let text = line(r#""zino: x""#) + &line("[1,2]") + &line(&long);
        let lines = journal(output(&text)).unwrap();
        assert_eq!(lines[0], (5, "zino: x".into()));
        assert_eq!((lines.len(), lines[1].1.chars().count()), (2, LINE));
        assert_eq!(journal(output("")), Ok(Vec::new()));
        assert_eq!(journal(output("{}")), Err(ReadError::InvalidOutput));
    }
}
