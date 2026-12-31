//! What Zino writes into the system journal for its history (ADR 0053).

/// Marks the entry of a change through the helper.
pub const CHANGE: &str = "5f6c1f0f3b0b4b6f9c5de0a4f4a1c7e2";

/// More names than this in one entry help nobody.
const MOST_OBJECTS: usize = 8;

/// A change that somebody asked the helper for, done or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// A fixed label such as `dataset.set`.
    pub op: String,
    /// Only names that passed their validation.
    pub objects: Vec<String>,
    /// The person that `serve` named.
    pub person: Option<String>,
    /// `done` or the code of the refusal.
    pub result: String,
    /// What the native command said that failed (ADR 0058).
    pub error: Option<String>,
}

impl Change {
    /// The fields of the entry beside its text.
    pub fn fields(&self) -> Vec<(&'static str, String)> {
        let mut fields = vec![
            ("MESSAGE_ID", CHANGE.to_owned()),
            ("ZINO_OP", self.op.clone()),
            ("ZINO_RESULT", self.result.clone()),
        ];
        let person = self.person.iter().map(|name| ("ZINO_PERSON", name.clone()));
        fields.extend(person);
        fields.extend(self.error.iter().map(|text| ("ZINO_ERROR", text.clone())));
        // journald keeps every value of a field that comes more than once.
        let objects = self.objects.iter().take(MOST_OBJECTS);
        fields.extend(objects.map(|name| ("ZINO_OBJECT", name.clone())));
        fields
    }
}

/// One entry in the native protocol of journald. Every value has its length in front, so that a
/// line break in it cannot begin another field.
pub fn datagram(fields: &[(&str, String)]) -> Vec<u8> {
    let mut data = Vec::new();
    for (name, value) in fields {
        data.extend_from_slice(name.as_bytes());
        data.push(b'\n');
        data.extend_from_slice(&(value.len() as u64).to_le_bytes());
        data.extend_from_slice(value.as_bytes());
        data.push(b'\n');
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_names_its_person_and_a_bounded_number_of_objects() {
        let change = Change {
            op: "share.samba".into(),
            objects: (0..20).map(|n| format!("share{n}")).collect(),
            person: Some("ada".into()),
            result: "command_failed".into(),
            error: Some("cannot open\nno such pool".into()),
        };
        let fields = change.fields();
        let all = |name| fields.iter().filter(move |(field, _)| *field == name);
        assert_eq!(all("ZINO_OBJECT").count(), MOST_OBJECTS);
        assert_eq!(
            all("ZINO_ERROR").next().unwrap().1,
            "cannot open\nno such pool"
        );
        assert_eq!(all("ZINO_PERSON").next().unwrap().1, "ada");
        let nobody = Change {
            person: None,
            ..change
        };
        assert!(
            nobody
                .fields()
                .iter()
                .all(|(name, _)| *name != "ZINO_PERSON")
        );
    }

    #[test]
    fn a_line_break_in_a_value_begins_no_field() {
        let data = datagram(&[("MESSAGE", "a\nZINO_OP=b".into())]);
        assert_eq!(data, b"MESSAGE\n\x0b\0\0\0\0\0\0\0a\nZINO_OP=b\n");
    }
}
