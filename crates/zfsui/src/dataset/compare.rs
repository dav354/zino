//! Bounded, display-only names from a native snapshot comparison.

use serde::{Deserialize, Serialize};

use super::SnapshotName;
use crate::zpool::{Capture, ReadError};

pub(crate) const MAX_DIFF_REPLY: u64 = 256 * 1024;
const MAX_ENTRIES: usize = 1_000;
// Leave room for the response fields, total count, and terminating newline.
const ENTRY_BYTES: usize = MAX_DIFF_REPLY as usize - 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compare {
    pub from: String,
    pub to: Option<String>,
}

impl Compare {
    pub(crate) fn dataset(&self) -> Option<&str> {
        let source = SnapshotName::parse(&self.from)?.dataset().as_str();
        if let Some(to) = &self.to
            && (to == &self.from || SnapshotName::parse(to)?.dataset().as_str() != source)
        {
            return None;
        }
        Some(source)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Entry {
    Added(String),
    Removed(String),
    Modified(String),
    Renamed { from: String, to: String },
}

impl Entry {
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Added(path) => format!("Added: {path}"),
            Self::Removed(path) => format!("Removed: {path}"),
            Self::Modified(path) => format!("Modified: {path}"),
            Self::Renamed { from, to } => format!("Renamed: {from} → {to}"),
        }
    }

    fn safe(&self) -> bool {
        let name = |p: &str| relative(p.as_bytes()) && !p.chars().any(unsafe_char);
        match self {
            Self::Added(p) | Self::Removed(p) | Self::Modified(p) => name(p),
            Self::Renamed { from, to } => name(from) && name(to),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comparison {
    pub total: usize,
    pub entries: Vec<Entry>,
}

impl Comparison {
    pub(crate) fn valid(&self) -> bool {
        self.entries.len() <= MAX_ENTRIES
            && self.entries.len() <= self.total
            && (self.total == 0 || !self.entries.is_empty())
            && self.entries.iter().all(Entry::safe)
    }
}

pub(crate) fn parse(capture: Capture<'_>, mountpoint: &str) -> Result<Comparison, ReadError> {
    let (stdout, stderr) = capture.complete()?;
    if !stderr.is_empty() || !mountpoint.starts_with('/') {
        return Err(ReadError::InvalidOutput);
    }
    let mut result = Comparison {
        total: 0,
        entries: Vec::new(),
    };
    if stdout.is_empty() {
        return Ok(result);
    }
    let output = stdout.strip_suffix(b"\n").ok_or(ReadError::InvalidOutput)?;
    let root = mountpoint.trim_end_matches('/').as_bytes();
    let mut remaining = ENTRY_BYTES;
    for row in output.split(|b| *b == b'\n') {
        let mut fields = row.split(|b| *b == b'\t');
        let op = fields.next().ok_or(ReadError::InvalidOutput)?;
        let first = fields
            .next()
            .and_then(|path| name(path, root))
            .ok_or(ReadError::InvalidOutput)?;
        let entry = match (op, fields.next(), fields.next()) {
            (b"+", None, None) => Entry::Added(first),
            (b"-", None, None) => Entry::Removed(first),
            (b"M", None, None) => Entry::Modified(first),
            // OpenZFS appends (+/-N) to a changed hard-link count, not to the path.
            (b"M", Some(count), None) if link_count(count) => Entry::Modified(first),
            (b"R", Some(to), None) => Entry::Renamed {
                from: first,
                to: name(to, root).ok_or(ReadError::InvalidOutput)?,
            },
            _ => return Err(ReadError::InvalidOutput),
        };
        result.total += 1;
        if result.entries.len() < MAX_ENTRIES && remaining != 0 {
            let bytes = serde_json::to_vec(&entry)
                .map_err(|_| ReadError::InvalidOutput)?
                .len()
                + 1;
            if bytes > remaining {
                remaining = 0;
            } else {
                remaining -= bytes;
                result.entries.push(entry);
            }
        }
    }
    if result.valid() {
        Ok(result)
    } else {
        Err(ReadError::InvalidOutput)
    }
}

fn link_count(value: &[u8]) -> bool {
    let digits = value
        .strip_prefix(b"(+")
        .or_else(|| value.strip_prefix(b"(-"));
    digits
        .and_then(|d| d.strip_suffix(b")"))
        .is_some_and(|d| !d.is_empty() && d.iter().all(u8::is_ascii_digit))
}

fn relative(path: &[u8]) -> bool {
    path == b"."
        || !path.contains(&0)
            && path
                .split(|b| *b == b'/')
                .all(|c| !matches!(c, b"" | b"." | b".."))
}

fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn name(mut raw: &[u8], root: &[u8]) -> Option<String> {
    let mut decoded = Vec::with_capacity(raw.len());
    while let Some((&byte, rest)) = raw.split_first() {
        if byte == b'\\' {
            let (octal, tail) = rest.split_at_checked(4)?;
            let value = octal.iter().try_fold(0_u16, |n, &b| {
                (b'0'..=b'7')
                    .contains(&b)
                    .then(|| n * 8 + u16::from(b - b'0'))
            })?;
            decoded.push(u8::try_from(value).ok()?);
            raw = tail;
        } else {
            decoded.push(byte);
            raw = rest;
        }
    }
    let path = decoded.strip_prefix(root)?;
    if path == b"/" || (!root.is_empty() && path.is_empty()) {
        return Some(".".into());
    }
    let path = path.strip_prefix(b"/")?;
    let path = path.strip_suffix(b"/").unwrap_or(path);
    if !relative(path) || path == b"." {
        return None;
    }
    let mut shown = String::new();
    for c in String::from_utf8_lossy(path).chars() {
        if unsafe_char(c) || c == '\\' {
            shown.extend(c.escape_default());
        } else {
            shown.push(c);
        }
    }
    Some(shown)
}
