//! Load, devices and SMART data.

use std::collections::BTreeMap;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::{GIB, MIB, Nas, drives};
use zino_core::query::Run;
use zino_core::zpool::ReadError;
use zino_system::metrics::{Device, Media, Reader, Source as File};

/// Steady load, as counters since the start.
impl Reader for Nas {
    fn read(&self, source: File) -> BoxFuture<'_, Result<String, ReadError>> {
        let ms = self.started.elapsed().as_millis() as u64;
        let text = match source {
            File::Arc => {
                let rows = [
                    ("hits", 974 * ms),
                    ("iohits", 0),
                    ("misses", 26 * ms),
                    ("size", 12 * GIB),
                    ("c", 14 * GIB),
                    ("c_max", 16 * GIB),
                ];
                let rows: Vec<_> = rows.iter().map(|(n, v)| format!("{n} 4 {v}")).collect();
                format!("9 1 0x01\nname type data\n{}", rows.join("\n"))
            }
            File::Stat => format!("cpu {} 0 {} {} 0 0 0 0\n", 15 * ms, 8 * ms, 77 * ms),
            File::PressureCpu => "some avg10=0.40 avg60=0.30 avg300=0.10 total=1\n".into(),
            File::PressureMemory => "some avg10=0.00 avg60=0.00 avg300=0.00 total=0\n\
                 full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
                .into(),
            File::PressureIo => "some avg10=6.20 avg60=5.00 avg300=4.00 total=9\n\
                 full avg10=5.80 avg60=4.60 avg300=3.70 total=8\n"
                .into(),
            File::Memory => {
                let kib = |gib: u64| gib << 20;
                format!("MemTotal: {} kB\nMemAvailable: {} kB\n", kib(32), kib(14))
            }
            File::NetDev => format!(
                "Inter-| Receive | Transmit\n face |bytes packets\n\
                 eth0: {} 0 0 0 0 0 0 0 {} 0 0 0 0 0 0 0\n",
                48 * MIB * ms / 1000,
                3 * MIB * ms / 1000
            ),
            File::DiskStats => {
                let disks = ["sda", "sdb", "sdc", "sdd", "sde", "sdf"]
                    .iter()
                    .enumerate();
                let mut lines: Vec<_> = disks
                    .map(|(i, name)| {
                        // Only the pool that is being scrubbed works.
                        let (mib, busy) = if i < 4 {
                            (100 + 5 * i as u64, 60)
                        } else {
                            (0, 0)
                        };
                        let sectors = 8 + mib * 2048 * ms / 1000;
                        let minor = 16 * i;
                        format!(
                            "8 {minor} {name} 1 0 {sectors} 1 0 0 0 0 0 {} 1",
                            busy * ms / 100
                        )
                    })
                    .collect();
                lines.push(format!("230 0 zd0 0 0 0 0 1 0 {} 1 0 0 0", 16 * ms / 1000));
                lines.join("\n")
            }
            File::Block => "sda 0 1\nsdb 0 1\nsdc 0 1\nsdd 0 1\nsde 0 1\nsdf 0 1\nzd0 0 0".into(),
            File::Interfaces => "eth0 1\nlo 0".into(),
        };
        Box::pin(std::future::ready(Ok(text)))
    }

    fn devices(&self, paths: Vec<String>) -> BoxFuture<'_, BTreeMap<String, Device>> {
        let known = paths.into_iter().filter_map(|path| {
            if let Some(device) = drives::find(&path) {
                return Some((path, device));
            }
            let node = path.strip_prefix("/dev/")?;
            let (name, media, inches, bytes) = match node.strip_suffix("p1") {
                Some(name) => (name, Media::Nvme, None, 256_060_514_304),
                None => match node.strip_suffix('1')? {
                    name @ ("sde" | "sdf") => (name, Media::Ssd, Some(25), 7_681_501_126_656),
                    name => (name, Media::Hdd, Some(35), 4_000_787_030_016),
                },
            };
            let device = Device {
                name: name.into(),
                media,
                inches,
                bytes: Some(bytes),
                model: Some("Invented disk".into()),
                serial: None,
            };
            Some((path, device))
        });
        Box::pin(std::future::ready(known.collect()))
    }
}

/// The same disk after its newest self-test failed.
pub(super) fn with_failed_test(read: Run) -> Run {
    let Run::Success { stdout, stderr } = read else {
        return read;
    };
    let mut doc: serde_json::Value = serde_json::from_slice(&stdout).unwrap();
    let test = "/ata_smart_self_test_log/extended/table/0/status";
    let status = json!({"value": 112, "string": "Completed: read failure", "passed": false});
    *doc.pointer_mut(test).unwrap() = status;
    let stdout = serde_json::to_vec(&doc).unwrap();
    Run::Success { stdout, stderr }
}

/// Shaped like smartctl 7.5: an aging hard disk, a sleeping one, an SSD and an NVMe drive.
pub(super) fn smart(path: &str) -> Run {
    let test = |hours: u64, passed: bool| {
        let string = if passed {
            "Completed without error"
        } else {
            "Completed: read failure"
        };
        json!({
            "type": {"value": 2, "string": "Extended offline"},
            "status": {"value": if passed { 0 } else { 112 }, "string": string, "passed": passed},
            "lifetime_hours": hours,
        })
    };
    let attribute = |id: u8, name: &str, raw: &str| {
        json!({
            "id": id, "name": name, "value": 100, "worst": 98, "thresh": 10, "when_failed": "",
            "raw": {"value": 0, "string": raw},
        })
    };
    let celsius = match path {
        "/dev/sda1" => 38,
        path if path.starts_with("/dev/nvme") => 44,
        _ => 36,
    };
    let mut doc = json!({
        "smartctl": {"version": [7, 5], "exit_status": 0},
        "serial_number": "EXAMPLE1001",
        "smart_support": {"available": true, "enabled": true},
        "smart_status": {"passed": true},
        "logical_block_size": 512,
        "temperature": {"current": celsius},
        "power_on_time": {"hours": 31_240},
    });
    let pending = if path == "/dev/sda1" { "8" } else { "0" };
    let ata = json!({"table": [
        attribute(5, "Reallocated_Sector_Ct", "0"),
        attribute(9, "Power_On_Hours", "31240"),
        attribute(194, "Temperature_Celsius", "36 (Min/Max 19/47)"),
        attribute(197, "Current_Pending_Sector", pending),
        attribute(199, "UDMA_CRC_Error_Count", "0"),
    ]});
    match path {
        "/dev/sdb1" => {
            doc = json!({"smartctl": {"version": [7, 5], "exit_status": 3}});
        }
        path if path.starts_with("/dev/nvme") => {
            doc["nvme_smart_health_information_log"] = json!({
                "critical_warning": 0, "percentage_used": 4, "media_errors": 0,
                "data_units_written": 351_562_500,
            });
            let can = path.starts_with("/dev/nvme0");
            doc["nvme_optional_admin_commands"] = json!({"self_test": can});
        }
        _ => {
            doc["ata_smart_attributes"] = ata;
            doc["ata_smart_data"] = json!({"capabilities": {"self_tests_supported": true}});
            // Three days, with a pause of three hours.
            let warm =
                |i: i64| (!(60..66).contains(&i)).then(|| 36 + (i % 48 - 24).abs() / 6 - i % 5 % 4);
            doc["ata_sct_temperature_history"] = json!({
                "logging_interval_minutes": 30,
                "table": (0..144).map(warm).collect::<Vec<_>>(),
            });
            doc["ata_smart_self_test_log"] =
                json!({"extended": {"table": [test(31_096, true), test(30_424, true)]}});
        }
    }
    Run::Success {
        stdout: serde_json::to_vec(&doc).unwrap(),
        stderr: Vec::new(),
    }
}
