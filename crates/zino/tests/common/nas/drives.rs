//! Two more pools on request: one with names from `/dev/disk/by-id`, one with many disks.

use serde_json::{Map, Value, json};

use super::TIB;
use zino_system::metrics::{Device, Media};

/// Name, GUID, health, size and allocated bytes.
pub(super) const POOLS: [(&str, u64, &str, u64, u64); 2] = [
    ("ids", 1003, "DEGRADED", 4 * TIB, TIB),
    ("rack", 1004, "DEGRADED", 785 * TIB, 412 * TIB),
];

const HDD: &str = "ata-ST18000NM000J-2TV103_";
const SHARED: &str = "nvme-Samsung_SSD_980_PRO_250GB_S5GZNX0R123456A";

/// A name as in `/dev/disk/by-id`, and what the kernel calls the disk while it is there.
struct Drive {
    id: String,
    kernel: Option<String>,
    state: &'static str,
}

fn drive(id: impl Into<String>, kernel: impl Into<String>) -> Drive {
    Drive {
        id: id.into(),
        kernel: Some(kernel.into()),
        state: "ONLINE",
    }
}

/// `sda` to `sdz`, then `sdaa`.
fn letters(mut n: usize) -> String {
    let mut name = String::new();
    loop {
        name.insert(0, char::from(b'a' + (n % 26) as u8));
        match n / 26 {
            0 => return format!("sd{name}"),
            more => n = more - 1,
        }
    }
}

/// The groups of eight times six disks in `rack`; one has failed and one is gone.
fn rack(group: usize) -> Vec<Drive> {
    let disks = (group * 6..group * 6 + 6).map(|n| {
        let mut disk = drive(format!("{HDD}ZL2{:05}", 10_007 * (n + 1)), letters(n));
        match n {
            19 => disk.state = "FAULTED",
            22 => (disk.state, disk.kernel) = ("UNAVAIL", None),
            _ => {}
        }
        disk
    });
    disks.collect()
}

fn all() -> Vec<Drive> {
    let flash = (0..2).map(|n| {
        let id = format!("nvme-SAMSUNG_MZQL21T9HCJR-00A07_S64GNE0R70{n}123");
        drive(id, format!("nvme{n}n1"))
    });
    let mut drives: Vec<_> = (0..8).flat_map(rack).chain(flash).collect();
    drives.push(drive(format!("{HDD}ZL2QX71P"), letters(48)));
    drives.extend(small());
    drives.push(drive(SHARED, "nvme2n1"));
    drives
}

fn small() -> Vec<Drive> {
    let disk = |serial: &str, n| drive(format!("ata-WDC_WD40EFRX-68N32N0_{serial}"), letters(n));
    let mut old = disk("WD-WCC7K4EF5GH6", 50);
    (old.state, old.kernel) = ("UNAVAIL", None);
    vec![
        disk("WD-WCC7K1AB2CD3", 49),
        old,
        disk("WD-WCC7K7JK8LM9", 51),
    ]
}

/// The disk behind a path.
pub(super) fn find(path: &str) -> Option<Device> {
    let id = path.strip_prefix("/dev/disk/by-id/")?;
    let disk = id.split_once("-part").map_or(id, |(disk, _)| disk);
    let name = all().into_iter().find(|drive| drive.id == disk)?.kernel?;
    let (model, serial) = disk.split_once('-')?.1.rsplit_once('_')?;
    let (media, inches, bytes) = match name.starts_with("nvme") {
        true => (Media::Nvme, None, 1_920_383_410_176),
        false => (Media::Hdd, Some(35), 18_000_207_937_536),
    };
    Some(Device {
        name,
        media,
        inches,
        bytes: Some(bytes),
        model: Some(model.replace('_', " ")),
        serial: Some(serial.into()),
    })
}

fn leaf(drive: &Drive, part: &str, class: &str, guid: u64) -> (String, Value) {
    let name = format!("{}{part}", drive.id);
    let faulted = drive.state == "FAULTED";
    let path = match part {
        "" => format!("/dev/disk/by-id/{name}-part1"),
        _ => format!("/dev/disk/by-id/{name}"),
    };
    let node = json!({
        "name": name, "vdev_type": "disk", "guid": guid.to_string(), "class": class,
        "state": drive.state, "path": path, "read_errors": "0", "write_errors": "0",
        "checksum_errors": if faulted { "214" } else { "0" },
        "trim_state": "UNTRIMMED", "trim_notsup": "0",
    });
    (name, node)
}

fn group(name: &str, class: &str, guid: u64, members: Map<String, Value>) -> (String, Value) {
    let healthy = members.values().all(|node| node["state"] == "ONLINE");
    let node = json!({
        "name": name, "vdev_type": name.trim_end_matches(|c: char| !c.is_alphabetic()), "guid": guid.to_string(),
        "class": class, "state": if healthy { "ONLINE" } else { "DEGRADED" },
        "read_errors": "0", "write_errors": "0", "checksum_errors": "0", "vdevs": members,
    });
    (name.into(), node)
}

/// The records of both pools in `zpool status`.
pub(super) fn status(dead: bool) -> [(String, Value); 2] {
    let record = |(name, guid, state, ..): (&str, u64, &str, u64, u64), data| {
        let (_, mut root) = group(name, "normal", guid, data);
        root["vdev_type"] = json!("root");
        json!({
            "name": name, "state": state, "pool_guid": guid.to_string(),
            "vdevs": { name: root }, "error_count": "0",
        })
    };
    let [ids, rack_pool] = POOLS;

    // A disk is being replaced, and one NVMe drive holds both log and cache.
    let [mut good, old, new] = small().try_into().ok().unwrap();
    if dead {
        good.state = "UNAVAIL";
    }
    let replacing = [
        leaf(&old, "", "normal", 3101),
        leaf(&new, "", "normal", 3102),
    ];
    let mirror = [
        leaf(&good, "", "normal", 3100),
        group("replacing-1", "normal", 2101, Map::from_iter(replacing)),
    ];
    let mirror = group("mirror-0", "normal", 2100, Map::from_iter(mirror));
    let mut small = record(ids, Map::from_iter([mirror]));
    let shared = drive(SHARED, "");
    small["logs"] = Map::from_iter([leaf(&shared, "-part1", "log", 3103)]).into();
    small["l2cache"] = Map::from_iter([leaf(&shared, "-part2", "l2cache", 3104)]).into();

    let raidz = (0..8).map(|n| {
        let guids = 3200 + 6 * n as u64..;
        let disks = rack(n).into_iter().zip(guids);
        let disks = disks.map(|(disk, guid)| leaf(&disk, "", "normal", guid));
        group(
            &format!("raidz2-{n}"),
            "normal",
            2200 + n as u64,
            disks.collect(),
        )
    });
    let mut large = record(rack_pool, raidz.collect());
    let rest = &all()[48..51];
    let special = [
        leaf(&rest[0], "", "special", 3300),
        leaf(&rest[1], "", "special", 3301),
    ];
    let special = group("mirror-8", "special", 2300, Map::from_iter(special));
    large["special"] = Map::from_iter([special]).into();
    let (name, mut spare) = leaf(&rest[2], "", "spare", 3302);
    spare["state"] = json!("AVAIL");
    for count in ["read_errors", "write_errors", "checksum_errors"] {
        spare.as_object_mut().unwrap().remove(count);
    }
    large["spares"] = json!({ name: spare });
    [(ids.0.into(), small), (rack_pool.0.into(), large)]
}
