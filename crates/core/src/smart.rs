//! What a disk says about itself, read with `smartctl` by the helper (ADR 0041).

use crate::schedule::selftest::Test;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::format::plural;

/// The answer for one disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Smart {
    /// `smartctl` is not installed.
    Missing,
    /// The disk is in standby and was not woken.
    Asleep,
    /// The disk or its controller offers no SMART data.
    Unsupported,
    Report(Box<Report>),
}

/// Every value is absent if the disk does not report it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Report {
    pub serial: Option<String>,
    /// The disk's own verdict.
    pub passed: Option<bool>,
    pub celsius: Option<u64>,
    pub history: Option<History>,
    pub hours: Option<u64>,
    pub reallocated: Option<u64>,
    /// Sectors waiting to be read again or replaced.
    pub pending: Option<u64>,
    pub cable_errors: Option<u64>,
    pub media_errors: Option<u64>,
    /// Percent of the rated lifetime; may exceed 100.
    pub wear: Option<u64>,
    /// Whether the disk can test itself. SAS disks do not say.
    pub self_tests: Option<bool>,
    pub written_bytes: Option<u64>,
    /// The newest first.
    pub tests: Vec<SelfTest>,
    pub attributes: Vec<Attribute>,
}

impl Report {
    /// What speaks against the disk, one sentence each. The only place that judges a report.
    pub fn findings(&self) -> Vec<String> {
        let mut found = Vec::new();
        if self.passed == Some(false) {
            found.push("The disk itself reports that it is failing. Replace it soon.".into());
        }
        for row in self.attributes.iter().filter(|a| a.failing) {
            found.push(format!(
                "{} is below the limit of the manufacturer.",
                row.name
            ));
        }
        if let Some(count) = self.pending.filter(|n| *n > 0) {
            let sectors = plural(count, "sector");
            found.push(format!("{sectors} could not be read. Plan a replacement."));
        }
        if let Some(count) = self.media_errors.filter(|n| *n > 0) {
            let errors = plural(count, "media error");
            found.push(format!("The disk counted {errors}. Plan a replacement."));
        }
        if self.wear.is_some_and(|percent| percent >= 100) {
            found.push("The disk has reached its rated lifetime.".into());
        }
        if self.tests.first().is_some_and(|t| t.passed == Some(false)) {
            found.push("The last self-test failed. Plan a replacement.".into());
        }
        found
    }

    /// Whether the newest finished test of this kind failed. A short one that passed says nothing
    /// about a long one before it.
    pub fn test_failed(&self, test: Test) -> bool {
        let kind = match test {
            Test::Short => "Short",
            Test::Long => "Extended",
        };
        let ended = self.tests.iter().filter(|test| test.passed.is_some());
        let mut ended = ended.filter(|test| test.kind.starts_with(kind));
        ended.next().is_some_and(|test| test.passed == Some(false))
    }
}

/// Temperatures in °C that the disk recorded itself, the oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct History {
    /// Between two values.
    pub minutes: u64,
    /// `None` where the disk was off.
    pub celsius: Vec<Option<i8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelfTest {
    pub kind: String,
    pub result: String,
    pub passed: Option<bool>,
    /// The disk's power-on hours when the test ended.
    pub hours: Option<u64>,
}

/// One row of the ATA attribute table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attribute {
    pub id: u8,
    pub name: String,
    pub value: u8,
    pub worst: u8,
    pub threshold: u8,
    pub failing: bool,
    pub raw: String,
}

/// The status `-n standby,3` asks for if the disk sleeps.
const ASLEEP: u64 = 3;
const TESTS: usize = 5;
// ATA has 30 attributes. Both limits keep the answer below the helper's reply limit.
const ATTRIBUTES: usize = 40;
const TEXT: usize = 48;
// Disks keep 128 or 478 values.
const HISTORY: usize = 512;

/// Without waking a disk in standby.
pub fn args(node: &str) -> [&str; 6] {
    ["-n", "standby,3", "-j", "-x", "--", node]
}

/// Read the output of [`args`], or `None` if it is not from `smartctl`.
pub fn parse(stdout: &[u8]) -> Option<Smart> {
    let doc: Value = serde_json::from_slice(stdout).ok()?;
    let status = doc.pointer("/smartctl/exit_status")?.as_u64()?;
    if status == ASLEEP {
        return Some(Smart::Asleep);
    }
    let on = |field: &str| doc.pointer(&format!("/smart_support/{field}")) == Some(&true.into());
    // An emulated disk "passes" and reports 0 degrees although it has no SMART data.
    if !on("available") || doc.pointer("/smart_support/enabled") == Some(&false.into()) {
        return Some(Smart::Unsupported);
    }
    let number = |path: &str| doc.pointer(path)?.as_u64();
    let attributes: Vec<_> = list(&doc, "/ata_smart_attributes/table")
        .filter_map(attribute)
        .take(ATTRIBUTES)
        .collect();
    // Vendors pack several counters into some raw values; those are not plain numbers.
    let count = |id: u8, name: &str| {
        let mut rows = attributes.iter();
        let row = rows.find(|a| a.id == id && a.name.contains(name))?;
        row.raw.parse().ok()
    };
    let nvme = "/nvme_smart_health_information_log";
    let sector = number("/logical_block_size").unwrap_or(512);
    let written = list(&doc, "/ata_device_statistics/pages")
        .flat_map(|page| list(page, "/table"))
        .find(|row| row["name"] == "Logical Sectors Written")
        .and_then(|row| row["value"].as_u64()?.checked_mul(sector));
    // NVMe counts in units of 1000 blocks of 512 bytes.
    let units = number(&format!("{nvme}/data_units_written"));
    Some(Smart::Report(Box::new(Report {
        serial: doc["serial_number"].as_str().map(text),
        passed: doc.pointer("/smart_status/passed").and_then(Value::as_bool),
        celsius: number("/temperature/current").filter(|n| *n > 0),
        history: history(&doc),
        hours: number("/power_on_time/hours"),
        reallocated: count(5, "Realloc").or(number("/scsi_grown_defect_list")),
        pending: count(197, "Pending"),
        cable_errors: count(199, "CRC"),
        media_errors: number(&format!("{nvme}/media_errors")),
        wear: number("/endurance_used/current_percent")
            .or(number(&format!("{nvme}/percentage_used")))
            .or(number("/scsi_percentage_used_endurance_indicator")),
        self_tests: self_tests(&doc),
        written_bytes: written.or(units.and_then(|n| n.checked_mul(512_000))),
        tests: tests(&doc),
        attributes,
    })))
}

fn list<'a>(doc: &'a Value, path: &str) -> impl Iterator<Item = &'a Value> {
    doc.pointer(path)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// Shortened and without control characters; the disk chooses these texts.
fn text(value: &str) -> String {
    let kept = value
        .trim()
        .chars()
        .filter(|c| !crate::format::misleading(*c));
    kept.take(TEXT).collect()
}

fn history(doc: &Value) -> Option<History> {
    let log = "/ata_sct_temperature_history";
    let minutes = doc.pointer(&format!("{log}/logging_interval_minutes"))?;
    let values: Vec<_> = list(doc, &format!("{log}/table"))
        .map(|value| i8::try_from(value.as_i64()?).ok())
        .collect();
    // A new disk has not filled its record yet.
    let first = values.iter().position(Option::is_some)?;
    let first = first.max(values.len().saturating_sub(HISTORY));
    Some(History {
        minutes: minutes.as_u64().filter(|n| (1..=1440).contains(n))?,
        celsius: values[first..].to_vec(),
    })
}

fn attribute(row: &Value) -> Option<Attribute> {
    let small = |field: &str| u8::try_from(row[field].as_u64()?).ok();
    Some(Attribute {
        id: small("id")?,
        name: text(row["name"].as_str()?),
        value: small("value")?,
        worst: small("worst")?,
        threshold: small("thresh")?,
        failing: row["when_failed"] == "now",
        raw: text(row["raw"]["string"].as_str()?),
    })
}

/// Whether the disk says that it can test itself.
fn self_tests(doc: &Value) -> Option<bool> {
    let said = doc
        .pointer("/ata_smart_data/capabilities/self_tests_supported")
        .or(doc.pointer("/nvme_optional_admin_commands/self_test"))
        .and_then(Value::as_bool);
    if said.is_some() || doc["device"]["protocol"] != "NVMe" {
        return said;
    }
    // smartctl 7.4 shows the log of a drive that can, and sets bit 2 if it could not read one.
    if doc.get("nvme_self_test_log").is_some() {
        return Some(true);
    }
    let exit = doc.pointer("/smartctl/exit_status")?.as_u64()?;
    (exit & 4 == 0).then_some(false)
}

fn tests(doc: &Value) -> Vec<SelfTest> {
    let ata = ["extended", "standard"]
        .map(|log| format!("/ata_smart_self_test_log/{log}/table"))
        .into_iter()
        .find(|path| list(doc, path).next().is_some());
    if let Some(path) = ata {
        let rows = list(doc, &path).filter_map(|row| {
            Some(SelfTest {
                kind: text(row["type"]["string"].as_str()?),
                result: text(row["status"]["string"].as_str()?),
                passed: row["status"]["passed"].as_bool(),
                hours: row["lifetime_hours"].as_u64(),
            })
        });
        return rows.take(TESTS).collect();
    }
    let rows = list(doc, "/nvme_self_test_log/table").filter_map(|row| {
        // 0 is success; 1 to 4, 8 and 9 mean aborted, 5 to 7 failed.
        let passed = match row["self_test_result"]["value"].as_u64()? {
            0 => Some(true),
            5..=7 => Some(false),
            _ => None,
        };
        Some(SelfTest {
            kind: text(row["self_test_code"]["string"].as_str()?),
            result: text(row["self_test_result"]["string"].as_str()?),
            passed,
            hours: row["power_on_hours"].as_u64(),
        })
    });
    rows.take(TESTS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::selftest::TESTS;

    #[test]
    fn only_what_the_disk_reports_is_kept() {
        let read = |doc: Value| parse(&serde_json::to_vec(&doc).unwrap());
        let status = |status: u8| serde_json::json!({"exit_status": status});
        assert_eq!(read(serde_json::json!({})), None);
        assert_eq!(parse(b"Permission denied"), None);
        // A virtual disk "reports" 0 degrees and an exit status of 4.
        let emulated = serde_json::json!({
            "smartctl": status(4), "smart_support": {"available": false},
            "temperature": {"current": 0}, "serial_number": "x",
        });
        assert_eq!(read(emulated), Some(Smart::Unsupported));
        let asleep = serde_json::json!({"smartctl": status(3)});
        assert_eq!(read(asleep), Some(Smart::Asleep));

        let row = |id: u8, name: &str, raw: &str| {
            serde_json::json!({
                "id": id, "name": name, "value": 100, "worst": 100, "thresh": 0,
                "when_failed": "now", "raw": {"value": 7, "string": raw},
            })
        };
        let disk = serde_json::json!({
            "smartctl": status(0), "smart_support": {"available": true, "enabled": true},
            "ata_smart_attributes": {"table": [
                row(5, "Reallocated_Sector_Ct", "12 (3 4)"),
                row(197, "Vendor_Thing", "9"),
                row(199, "CRC\u{202e}Error\n", "2"),
            ]},
        });
        let Some(Smart::Report(report)) = read(disk) else {
            panic!("no report")
        };
        // Packed raw values and other meanings of an ID are not counts.
        let counts = (report.reallocated, report.pending, report.cable_errors);
        assert_eq!(counts, (None, None, Some(2)));
        assert_eq!((report.passed, report.hours), (None, None));
        assert_eq!(report.attributes[2].name, "CRCError");
        assert!(report.attributes[2].failing);
        assert_eq!(report.history, None);
    }

    #[test]
    fn a_failed_test_counts_until_one_of_its_kind_passes() {
        let failed = |tests: &[(&str, Option<bool>)]| {
            let tests = tests.iter().map(|(kind, passed)| SelfTest {
                kind: (*kind).into(),
                result: String::new(),
                passed: *passed,
                hours: None,
            });
            let report = Report {
                tests: tests.collect(),
                ..Report::default()
            };
            TESTS.map(|test| report.test_failed(test))
        };
        let (long, short) = ("Extended offline", "Short offline");
        assert_eq!(failed(&[]), [false, false]);
        let other = [(short, Some(true)), (long, Some(false))];
        assert_eq!(failed(&other), [false, true]);
        assert_eq!(failed(&[("Short", Some(false))]), [true, false]);
        // An aborted one says nothing.
        assert_eq!(failed(&[(long, None), (long, Some(false))]), [false, true]);
        let passed = [(long, Some(true)), (long, Some(false))];
        assert_eq!(failed(&passed), [false, false]);
        assert_eq!(failed(&[("Conveyance offline", Some(false))]), [false; 2]);
    }

    #[test]
    fn a_disk_says_whether_it_can_test_itself() {
        let read = |part: Value| {
            let mut doc = part;
            if doc.get("smartctl").is_none() {
                doc["smartctl"] = serde_json::json!({"exit_status": 0});
            }
            doc["smart_support"] = serde_json::json!({"available": true});
            let Some(Smart::Report(report)) = parse(&serde_json::to_vec(&doc).unwrap()) else {
                panic!("no report")
            };
            report.self_tests
        };
        let ata = |can: bool| {
            let can = serde_json::json!({"self_tests_supported": can});
            read(serde_json::json!({"ata_smart_data": {"capabilities": can}}))
        };
        let nvme = serde_json::json!({"nvme_optional_admin_commands": {"self_test": false}});
        assert_eq!((ata(true), ata(false)), (Some(true), Some(false)));
        assert_eq!(read(nvme), Some(false));
        let log = serde_json::json!({"nsid": -1});
        let device = serde_json::json!({"protocol": "NVMe"});
        let unread = serde_json::json!({"exit_status": 4});
        assert_eq!(
            read(serde_json::json!({"device": device, "nvme_self_test_log": log})),
            Some(true)
        );
        assert_eq!(read(serde_json::json!({"device": device})), Some(false));
        assert_eq!(
            read(serde_json::json!({"device": device, "smartctl": unread})),
            None
        );
        // A SAS disk does not say it.
        assert_eq!(read(serde_json::json!({})), None);
    }

    #[test]
    fn the_record_of_a_disk_starts_with_its_first_value() {
        let read = |minutes: u64, table: Vec<Option<i64>>| {
            let doc = serde_json::json!({
                "smartctl": {"exit_status": 0}, "smart_support": {"available": true},
                "ata_sct_temperature_history": {
                    "logging_interval_minutes": minutes, "table": table,
                },
            });
            let Some(Smart::Report(report)) = parse(&serde_json::to_vec(&doc).unwrap()) else {
                panic!("no report")
            };
            report.history
        };
        let table = vec![None, None, Some(-3), None, Some(41), Some(900)];
        let expected = History {
            minutes: 10,
            celsius: vec![Some(-3), None, Some(41), None],
        };
        assert_eq!(read(10, table), Some(expected));
        // The newest values count.
        let long = (0..600).map(|n| Some(n / 10)).collect();
        let kept = read(1440, long).unwrap().celsius;
        assert_eq!((kept.len(), kept[0], kept[511]), (512, Some(8), Some(59)));
        for (minutes, table) in [(10, vec![]), (10, vec![None]), (0, vec![Some(1)])] {
            assert_eq!(read(minutes, table), None);
        }
        assert_eq!(read(1441, vec![Some(1)]), None);
    }
}
