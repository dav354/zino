//! Metric readers and rates against guest captures and synthetic files, without /proc.

mod common;

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Value, json};

use common::{Files, guest_elapsed, guest_metrics};
use zfsui::metrics::{Collector, Source};
use zfsui::zpool::ReadError;

/// Two readings `elapsed` apart, as the collector would take them.
async fn pair(
    files: &Files,
    next: HashMap<Source, Result<String, ReadError>>,
    elapsed: Duration,
) -> (Value, Value) {
    let mut collector = Collector::default();
    let first = collector.sample(files).await;
    tokio::time::advance(elapsed).await;
    files.set(next);
    let second = collector.sample(files).await;
    (first, second)
}

fn guest_pair_elapsed(phase: &str) -> Duration {
    Duration::from_secs_f64(guest_elapsed(phase))
}

fn names(section: &Value) -> Vec<&str> {
    section["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect()
}

fn row<'v>(section: &'v Value, name: &str) -> &'v Value {
    section["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == name)
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn known_counter_deltas() {
    let stat = |busy: u64, idle: u64| {
        format!("cpu  {busy} 0 0 {idle} 0 0 0 0 0 0\ncpu0 1 0 0 1 0 0 0 0 0 0\n")
    };
    let net = |rx: u64| {
        format!(
            "Inter-|   Receive |  Transmit\n face |bytes packets|bytes\n    lo: 999 1 0 0 0 0 0 0 999 1 0 0 0 0 0 0\n  eth0: {rx} 1 0 0 0 0 0 0 10 1 0 0 0 0 0 0\n"
        )
    };
    let files = |busy, idle, rx| -> HashMap<Source, Result<String, ReadError>> {
        HashMap::from([
            (Source::Arc, Ok("13 1 0x01 3 144 1 1\nname type data\nsize 4 1073741824\nc 4 2147483648\nc_max 4 4294967296\n".into())),
            (Source::Stat, Ok(stat(busy, idle))),
            (Source::PressureCpu, Ok("some avg10=0.00 avg60=0.00 avg300=0.00 total=0\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n".into())),
            (Source::PressureMemory, Ok("some avg10=1.50 avg60=0.00 avg300=0.00 total=9\nfull avg10=0.25 avg60=0.00 avg300=0.00 total=3\n".into())),
            (Source::PressureIo, Ok("some avg10=0.00 avg60=0.00 avg300=0.00 total=0\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n".into())),
            (Source::NetDev, Ok(net(rx))),
            (Source::DiskStats, Ok(String::new())),
            (Source::Block, Ok(String::new())),
        ])
    };
    let reader = Files::new(files(100, 300, 1000));
    let (first, second) = pair(&reader, files(125, 375, 5096), Duration::from_secs(2)).await;
    assert_eq!(first["cpu"]["data"]["busy_percent"], Value::Null);
    assert_eq!(
        first["network"]["data"][0]["rx_bytes_per_second"],
        Value::Null
    );
    assert_eq!(
        second["arc"]["data"],
        json!({"size_bytes": 1073741824u64, "target_bytes": 2147483648u64, "max_bytes": 4294967296u64})
    );
    assert_eq!(second["cpu"]["data"]["busy_percent"], 25.0);
    assert_eq!(
        second["pressure"]["memory"]["data"],
        json!({"some_avg10_percent": 1.5, "full_avg10_percent": 0.25})
    );
    assert_eq!(
        second["pressure"]["cpu"]["data"],
        json!({"some_avg10_percent": 0.0})
    );
    assert_eq!(names(&second["network"]), ["eth0"]);
    assert_eq!(row(&second["network"], "eth0")["rx_bytes_per_second"], 2048);
    assert_eq!(row(&second["network"], "eth0")["tx_bytes_per_second"], 0);
}

#[tokio::test(start_paused = true)]
async fn guest_workloads_give_the_expected_rates() {
    let cpu = Files::guest("cpu", "before");
    let (_, busy) = pair(
        &cpu,
        guest_metrics("cpu", "after"),
        guest_pair_elapsed("cpu"),
    )
    .await;
    let percent = busy["cpu"]["data"]["busy_percent"].as_f64().unwrap();
    assert!((20.0..35.0).contains(&percent), "{percent}");

    let raw = Files::guest("raw-disk", "before");
    let elapsed = guest_pair_elapsed("raw-disk");
    let (_, written) = pair(&raw, guest_metrics("raw-disk", "after"), elapsed).await;
    let vdd = row(&written["disks"], "vdd")["write_bytes_per_second"]
        .as_u64()
        .unwrap();
    let expected = 33554432.0 / elapsed.as_secs_f64();
    assert!(
        (vdd as f64 - expected).abs() < expected * 0.01,
        "{vdd} vs {expected}"
    );

    let lo = Files::guest("loopback", "before");
    let (_, sent) = pair(
        &lo,
        guest_metrics("loopback", "after"),
        guest_pair_elapsed("loopback"),
    )
    .await;
    assert_eq!(names(&sent["network"]), ["ens3"], "loopback is not shown");

    let pool = Files::guest("pool", "before");
    let (_, loaded) = pair(
        &pool,
        guest_metrics("pool", "after"),
        guest_pair_elapsed("pool"),
    )
    .await;
    let arc = &loaded["arc"]["data"];
    assert!(arc["size_bytes"].as_u64().unwrap() > 200 << 20, "{arc}");
    assert!(arc["max_bytes"].as_u64() >= arc["target_bytes"].as_u64());
    for name in ["vdb", "vdc"] {
        assert!(
            row(&loaded["disks"], name)["write_bytes_per_second"]
                .as_u64()
                .unwrap()
                > 50 << 20
        );
    }
}

#[tokio::test(start_paused = true)]
async fn only_whole_devices_with_io_are_listed_and_zvols_are_marked() {
    let files = Files::guest("idle", "before");
    let sample = Collector::default().sample(&files).await;
    let shown = names(&sample["disks"]);
    for hidden in ["vdb1", "vdb9", "vda1", "fd0", "sr0", "sr1"] {
        assert!(!shown.contains(&hidden), "{hidden} in {shown:?}");
    }
    for disk in ["vda", "vdb", "vdc", "vdd", "zd0"] {
        assert!(shown.contains(&disk), "{disk} missing from {shown:?}");
    }
    assert_eq!(row(&sample["disks"], "zd0")["zvol"], true);
    assert_eq!(row(&sample["disks"], "vdb")["zvol"], false);
}

#[tokio::test(start_paused = true)]
async fn resets_replacements_and_missing_time_are_unknown_but_zero_is_zero() {
    let disk =
        |minor: u64, written: u64| format!("254 {minor} vdb 1 0 8 0 1 0 {written} 0 0 0 0\n");
    let base = |minor, written, rx: u64| -> HashMap<Source, Result<String, ReadError>> {
        HashMap::from([
            (Source::DiskStats, Ok(disk(minor, written))),
            (Source::Block, Ok("vdb 0".into())),
            (
                Source::NetDev,
                Ok(format!("h\nh\n eth0: {rx} 0 0 0 0 0 0 0 7 0 0 0 0 0 0 0\n")),
            ),
        ])
    };
    let files = Files::new(base(16, 100, 500));
    let mut collector = Collector::default();
    collector.sample(&files).await;
    tokio::time::advance(Duration::from_secs(2)).await;
    // The counter went backwards, the device number changed, TX did not move.
    files.set(base(32, 50, 100));
    let second = collector.sample(&files).await;
    let vdb = row(&second["disks"], "vdb");
    assert_eq!(vdb["write_bytes_per_second"], Value::Null);
    assert_eq!(vdb["read_bytes_per_second"], Value::Null, "replaced device");
    let eth = row(&second["network"], "eth0");
    assert_eq!(eth["rx_bytes_per_second"], Value::Null);
    assert_eq!(eth["tx_bytes_per_second"], 0);
    // No time passed: no rate, even for a stable counter.
    let third = collector.sample(&files).await;
    assert_eq!(
        row(&third["network"], "eth0")["tx_bytes_per_second"],
        Value::Null
    );
}

#[tokio::test(start_paused = true)]
async fn one_failed_source_leaves_the_others() {
    let mut files = guest_metrics("idle", "before");
    files.insert(Source::Arc, Err(ReadError::Denied));
    files.insert(Source::PressureMemory, Err(ReadError::Unavailable));
    files.insert(Source::PressureIo, Ok("some avg10=NaN\n".into()));
    files.insert(Source::NetDev, Err(ReadError::Truncated));
    files.insert(Source::Block, Err(ReadError::TimedOut));
    let sample = Collector::default().sample(&Files::new(files)).await;
    assert_eq!(sample["arc"], json!({"error": "denied"}));
    assert_eq!(
        sample["pressure"]["memory"],
        json!({"error": "unavailable"})
    );
    assert_eq!(sample["pressure"]["io"], json!({"error": "invalid_output"}));
    assert_eq!(sample["network"], json!({"error": "truncated"}));
    assert_eq!(
        sample["disks"],
        json!({"error": "timed_out"}),
        "no unfiltered fallback"
    );
    assert!(sample["cpu"]["data"].is_object());
    assert!(sample["pressure"]["cpu"]["data"].is_object());
    assert!(sample["observed_at"].as_str().unwrap().ends_with('Z'));
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_removable_flag_hides_no_device_silently() {
    let mut files = guest_metrics("idle", "before");
    files.insert(Source::Block, Ok("vdb 0\nsr0".into()));
    let sample = Collector::default().sample(&Files::new(files)).await;
    assert_eq!(sample["disks"], json!({"error": "invalid_output"}));
}
