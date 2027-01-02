//! What a failed native command wrote to its standard error (ADR 0058).

use serde::{Deserialize, Serialize};

use crate::format::misleading;

/// The end of an error text without control characters. It is still foreign text: a page quotes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeText {
    pub lines: Vec<String>,
    /// Whether the command wrote more before this.
    pub cut: bool,
}

/// How a native write ended. One that failed may have said why.
pub type Wrote = Result<(), Option<NativeText>>;

impl NativeText {
    pub const MAX_BYTES: usize = 4 << 10;

    /// The text at the `end` of an output, of which more came before if it is `cut`.
    pub fn read(end: &[u8], cut: bool) -> Option<Self> {
        // The cut can go through a character.
        let rest = end.iter().take(3).take_while(|b| cut && **b & 0xc0 == 0x80);
        let text = String::from_utf8_lossy(&end[rest.count()..]);
        let plain = text.chars().filter_map(|c| match c {
            '\n' => Some(c),
            '\t' => Some(' '),
            c => (!misleading(c)).then_some(c),
        });
        let plain: String = plain.collect();
        // A replaced byte takes three.
        let mut start = plain.len().saturating_sub(Self::MAX_BYTES);
        while !plain.is_char_boundary(start) {
            start += 1;
        }
        let lines = plain[start..].lines().map(str::trim_end);
        let lines: Vec<_> = lines
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        (!lines.is_empty()).then_some(Self {
            lines,
            cut: cut || start > 0,
        })
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

/// The first text among the commands of one change; the later ones often only follow from it.
#[derive(Debug, Default)]
pub struct Told(pub Option<NativeText>);

impl Told {
    /// Whether the command worked. Otherwise keep what it said.
    pub fn ok(&mut self, wrote: Wrote) -> bool {
        match wrote {
            Ok(()) => true,
            Err(text) => {
                self.0 = self.0.take().or(text);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn read(text: &str) -> NativeText {
        NativeText::read(text.as_bytes(), false).unwrap()
    }

    #[test]
    fn only_the_characters_that_control_a_terminal_are_left_out() {
        let hostile = "\u{1b}[31mcannot\u{7} <b>destroy</b>\r\n\n\ttank\u{202e}/a\u{9b}0m\0\n";
        assert_eq!(
            read(hostile).lines,
            ["[31mcannot <b>destroy</b>", " tank/a0m"]
        );
        assert_eq!(read("a\nb").text(), "a\nb");
        assert_eq!(NativeText::read(b"", false), None);
        assert_eq!(NativeText::read(b"\x1b\n \n", true), None);
    }

    #[test]
    fn a_cut_leaves_no_half_character() {
        let text = "é€𝄞";
        for start in 0..="é€".len() {
            let read = NativeText::read(&text.as_bytes()[start..], true).unwrap();
            assert!(
                read.cut && text.ends_with(&read.text()),
                "{start}: {read:?}"
            );
        }
        // Without a cut they are bytes of the command.
        let read = NativeText::read(b"\x80a", false).unwrap();
        assert_eq!((read.text().as_str(), read.cut), ("\u{fffd}a", false));
    }

    #[test]
    fn the_first_command_that_says_something_counts() {
        let mut told = Told::default();
        assert!(told.ok(Ok(())));
        for text in [None, Some(read("first")), Some(read("second"))] {
            assert!(!told.ok(Err(text)));
        }
        assert_eq!(told.0, Some(read("first")));
    }

    proptest! {
        #[test]
        fn any_output_becomes_a_short_text(
            end in proptest::collection::vec(any::<u8>(), 0..=NativeText::MAX_BYTES),
            cut: bool,
        ) {
            if let Some(read) = NativeText::read(&end, cut) {
                prop_assert!(read.text().len() <= NativeText::MAX_BYTES);
                prop_assert!(!read.lines.iter().any(|line| line.contains(misleading)));
                // The reply has room for it.
                let json = serde_json::to_vec(&read).unwrap();
                prop_assert!(json.len() < 4 * NativeText::MAX_BYTES);
            }
        }
    }
}
