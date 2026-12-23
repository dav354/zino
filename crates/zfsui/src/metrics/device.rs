//! What a disk is, as far as the kernel tells an unprivileged account.

use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Hdd,
    Ssd,
    Nvme,
    /// A disk of a virtual machine, whose medium is unknown.
    Virtual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// The whole disk, also for a partition.
    pub name: String,
    pub media: Media,
    /// The width in tenths of an inch, as SATA and SAS disks report it.
    pub inches: Option<u8>,
    pub bytes: Option<u64>,
    pub model: Option<String>,
    pub serial: Option<String>,
}

impl Device {
    /// The disk behind a device node such as `/dev/disk/by-id/ata-X-part1`.
    pub(crate) fn find(path: &str) -> Option<Self> {
        let node = std::fs::canonicalize(path).ok()?;
        // The kernel writes the slash of names such as `cciss/c0d0` as `!`.
        let name = node.strip_prefix("/dev").ok()?.to_str()?.replace('/', "!");
        let mut dir = std::fs::canonicalize(Path::new("/sys/class/block").join(name)).ok()?;
        if dir.join("partition").exists() {
            dir.pop();
        }
        Self::read(&dir)
    }

    pub(crate) fn node(&self) -> String {
        format!("/dev/{}", self.name.replace('!', "/"))
    }

    fn read(dir: &Path) -> Option<Self> {
        let name = dir.file_name()?.to_str()?.to_owned();
        let text = |file: &str| {
            let bytes = bounded(&dir.join(file))?;
            let text = String::from_utf8(bytes).ok()?.trim().to_owned();
            (!text.is_empty()).then_some(text)
        };
        let model = text("device/model");
        let vendor = text("device/vendor");
        // QEMU, VMware, VirtualBox and Hyper-V name themselves as vendor or model.
        let emulated = ["QEMU", "VMware", "VBOX", "VirtualBox", "Virtual", "Msft"];
        let known = |text: &Option<String>| {
            text.as_deref()
                .is_some_and(|t| emulated.iter().any(|e| t.starts_with(e)))
        };
        let paravirtual = name.starts_with("vd") || name.starts_with("xvd");
        let media = if paravirtual || known(&vendor) || known(&model) {
            Media::Virtual
        } else if name.starts_with("nvme") {
            Media::Nvme
        } else if text("queue/rotational")? == "1" {
            Media::Hdd
        } else {
            Media::Ssd
        };
        Some(Self {
            inches: bounded(&dir.join("device/vpd_pgb1")).and_then(|page| inches(&page)),
            // Sectors of 512 bytes, whatever the disk uses itself.
            bytes: text("size")
                .and_then(|n| n.parse::<u64>().ok())
                .and_then(|n| n.checked_mul(512))
                .filter(|n| *n > 0),
            // NVMe, virtio, then the SCSI page "unit serial number".
            serial: text("device/serial")
                .or_else(|| text("serial"))
                .or_else(|| serial(&bounded(&dir.join("device/vpd_pg80"))?)),
            name,
            media,
            model,
        })
    }
}

fn serial(page: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(page.get(4..)?).ok()?.trim();
    let plain = !text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic() || b == b' ');
    (page.get(1) == Some(&0x80) && plain).then(|| text.to_owned())
}

/// The nominal form factor from the SCSI page "block device characteristics".
fn inches(page: &[u8]) -> Option<u8> {
    match (page.get(1)?, page.get(7)? & 0x0f) {
        (0xb1, 1) => Some(52),
        (0xb1, 2) => Some(35),
        (0xb1, 3) => Some(25),
        (0xb1, 4) => Some(18),
        _ => None,
    }
}

fn bounded(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(4096).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_serial_number_comes_from_the_kernel() {
        assert_eq!(serial(b"\0\x80\0\x08  AB-12 "), Some("AB-12".into()));
        for page in [
            &b"\0\x80\0\0"[..],
            b"\0\x83\0\x04AB12",
            b"\0\x80\0\x03A\nB",
            b"",
        ] {
            assert_eq!(serial(page), None);
        }
        let virtio = disk("vdz", &[("serial", b"zfsui-pool\n"), ("size", b"8\n")]).unwrap();
        assert_eq!(virtio.serial.as_deref(), Some("zfsui-pool"));
    }

    fn disk(name: &str, files: &[(&str, &[u8])]) -> Option<Device> {
        let root = std::env::temp_dir().join(format!("zfsui-device-{}", std::process::id()));
        let dir = root.join(name);
        for part in ["device", "queue"] {
            std::fs::create_dir_all(dir.join(part)).unwrap();
        }
        for (file, bytes) in files {
            std::fs::write(dir.join(file), bytes).unwrap();
        }
        let found = Device::read(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        found
    }

    #[test]
    fn a_disk_reports_medium_width_and_size() {
        let page = [0, 0xb1, 0, 0x3c, 0x1c, 0x20, 0, 0x02];
        let found = disk(
            "sda",
            &[
                ("queue/rotational", b"1\n"),
                ("size", b"7814037168\n"),
                ("device/vendor", b"ATA     \n"),
                ("device/model", b"WDC WD40EFRX-68N\n"),
                ("device/vpd_pgb1", &page),
            ],
        );
        assert_eq!(
            found,
            Some(Device {
                name: "sda".into(),
                media: Media::Hdd,
                inches: Some(35),
                bytes: Some(4_000_787_030_016),
                model: Some("WDC WD40EFRX-68N".into()),
                serial: None,
            })
        );
    }

    #[test]
    fn missing_facts_stay_unknown_and_virtual_disks_claim_no_medium() {
        let nvme = disk("nvme0n1", &[("size", b"0\n")]).unwrap();
        assert_eq!(nvme.media, Media::Nvme);
        assert_eq!((nvme.inches, nvme.bytes, nvme.model), (None, None, None));
        let rotating = ("queue/rotational", &b"1\n"[..]);
        let guest = disk("sdb", &[rotating, ("device/vendor", b"QEMU\n")]).unwrap();
        assert_eq!(guest.media, Media::Virtual);
        assert_eq!(disk("vda", &[rotating]).unwrap().media, Media::Virtual);
        for (name, model) in [("nvme0n1", "QEMU NVMe Ctrl"), ("sdd", "VBOX HARDDISK")] {
            let found = disk(name, &[rotating, ("device/model", model.as_bytes())]);
            assert_eq!(found.unwrap().media, Media::Virtual, "{model}");
        }
        // Without the medium the disk is unknown.
        assert_eq!(disk("sdc", &[("size", b"8\n")]), None);
    }

    #[test]
    fn only_device_nodes_are_looked_up() {
        assert_eq!(Device::find("/proc/version"), None);
        assert_eq!(Device::find("/dev/../proc/version"), None);
        assert_eq!(Device::find("sda"), None);
    }
}
