//! Host load from fixed `/proc` and `/sys` files (ADR 0037).
//!
//! One collector per `serve` process keeps the latest sample and a history. Rates need two comparable readings; anything else
//! is unknown, never zero.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};
use std::{fs, io};

use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::Instant;

use zino_core::format::rfc3339;
use zino_core::zpool::ReadError;

mod device;
mod history;
mod store;
pub use device::{Device, Media};
pub use history::{History, Range};

/// Time between samples.
pub const INTERVAL: Duration = Duration::from_secs(2);
/// How much history a crash may cost.
const SAVE: Duration = Duration::from_secs(3600);
/// The guest's largest source, arcstats, was about 6 KiB.
const LIMIT: usize = 256 << 10;
const TIMEOUT: Duration = Duration::from_secs(1);
const MAX_DEVICES: usize = 4096;

/// The complete set of files the collector may read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    Arc,
    Stat,
    PressureCpu,
    PressureMemory,
    PressureIo,
    NetDev,
    DiskStats,
    Memory,
    /// Whole block devices from `/sys/block`, one `name removable hardware` record per line.
    Block,
    /// Interfaces from `/sys/class/net`, one `name hardware` record per line.
    Interfaces,
}

impl Source {
    pub fn path(self) -> &'static str {
        match self {
            Self::Arc => "/proc/spl/kstat/zfs/arcstats",
            Self::Stat => "/proc/stat",
            Self::PressureCpu => "/proc/pressure/cpu",
            Self::PressureMemory => "/proc/pressure/memory",
            Self::PressureIo => "/proc/pressure/io",
            Self::NetDev => "/proc/net/dev",
            Self::DiskStats => "/proc/diskstats",
            Self::Memory => "/proc/meminfo",
            Self::Block => "/sys/block",
            Self::Interfaces => "/sys/class/net",
        }
    }
}

/// Reads a [`Source`]. The live implementation is [`Proc`]; tests replay captures.
pub trait Reader: Send + Sync + 'static {
    fn read(&self, source: Source) -> BoxFuture<'_, Result<String, ReadError>>;

    /// What the kernel knows about the disks behind these device nodes. An unknown one is
    /// absent.
    fn devices(&self, paths: Vec<String>) -> BoxFuture<'_, BTreeMap<String, Device>>;
}

/// Reads the real files as the current, unprivileged user.
pub struct Proc;

impl Reader for Proc {
    fn read(&self, source: Source) -> BoxFuture<'_, Result<String, ReadError>> {
        Box::pin(async move {
            // shortcut: a hung read keeps its blocking thread; /proc and /sys answer at once.
            let work = tokio::task::spawn_blocking(move || read_bounded(source));
            match tokio::time::timeout(TIMEOUT, work).await {
                Ok(Ok(result)) => result,
                Ok(Err(_)) => Err(ReadError::CommandFailed),
                Err(_) => Err(ReadError::TimedOut),
            }
        })
    }

    fn devices(&self, paths: Vec<String>) -> BoxFuture<'_, BTreeMap<String, Device>> {
        Box::pin(async move {
            let work = tokio::task::spawn_blocking(move || {
                let known = paths.into_iter().filter_map(|path| {
                    let device = Device::find(&path)?;
                    Some((path, device))
                });
                known.collect()
            });
            // The page then calls the devices unknown.
            let found = tokio::time::timeout(TIMEOUT, work).await;
            found.ok().and_then(Result::ok).unwrap_or_default()
        })
    }
}

fn read_bounded(source: Source) -> Result<String, ReadError> {
    if matches!(source, Source::Block | Source::Interfaces) {
        return devices(source, Path::new(source.path()));
    }
    let file = fs::File::open(source.path()).map_err(io)?;
    let mut buf = Vec::new();
    file.take(LIMIT as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(io)?;
    if buf.len() > LIMIT {
        return Err(ReadError::Truncated);
    }
    String::from_utf8(buf).map_err(|_| ReadError::InvalidOutput)
}

/// One record per device in `dir`. An entry that cannot be read is absent, not an error for all.
fn devices(source: Source, dir: &Path) -> Result<String, ReadError> {
    let mut devices = BTreeMap::new();
    for entry in fs::read_dir(dir).map_err(io)? {
        if devices.len() == MAX_DEVICES {
            return Err(ReadError::Truncated);
        }
        let entry = entry.map_err(io)?;
        let path = entry.path();
        // The bonding module puts the plain file `bonding_masters` between the interfaces.
        if !path.is_dir() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        // The kernel links stacked and virtual devices to no hardware.
        let Ok(hardware) = path.join("device").try_exists().map(u8::from) else {
            continue;
        };
        if source == Source::Interfaces {
            devices.insert(name, hardware.to_string());
            continue;
        }
        let mut flag = String::new();
        let read = fs::File::open(path.join("removable"))
            .and_then(|file| file.take(16).read_to_string(&mut flag));
        match read {
            Ok(_) => {}
            // Unplugged since the listing.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io(e)),
        }
        devices.insert(name, format!("{} {hardware}", flag.trim()));
    }
    let lines: Vec<_> = devices.iter().map(|(n, r)| format!("{n} {r}")).collect();
    Ok(lines.join("\n"))
}

fn io(error: io::Error) -> ReadError {
    match error.kind() {
        io::ErrorKind::NotFound => ReadError::Unavailable,
        io::ErrorKind::PermissionDenied => ReadError::Denied,
        _ => ReadError::CommandFailed,
    }
}

/// Cumulative counters of one disk since boot.
#[derive(Clone, Copy)]
struct Disk {
    /// Major and minor number.
    id: (u64, u64),
    read: u64,
    written: u64,
    busy_ms: u64,
    /// Not stacked on other devices, so it can count toward a total.
    hardware: bool,
}

/// Cumulative counters kept between samples to derive rates.
#[derive(Default)]
struct Counters {
    cpu: Option<[u64; 8]>,
    net: BTreeMap<String, (u64, u64)>,
    disks: BTreeMap<String, Disk>,
    /// ARC hits and all ARC accesses.
    arc: Option<(u64, u64)>,
}

/// Derives rates from consecutive readings. Start a new one after any pause.
#[derive(Default)]
pub struct Collector {
    previous: Option<(Instant, Counters)>,
}

impl Collector {
    pub async fn sample(&mut self, reader: &dyn Reader) -> Value {
        let observed_at = SystemTime::now();
        let now = Instant::now();
        let (arc, stat, cpu_psi, memory_psi, io_psi, net, diskstats, memory, block, links) = tokio::join!(
            reader.read(Source::Arc),
            reader.read(Source::Stat),
            reader.read(Source::PressureCpu),
            reader.read(Source::PressureMemory),
            reader.read(Source::PressureIo),
            reader.read(Source::NetDev),
            reader.read(Source::DiskStats),
            reader.read(Source::Memory),
            reader.read(Source::Block),
            reader.read(Source::Interfaces),
        );
        let (before, elapsed) = match self.previous.take() {
            Some((at, counters)) => (counters, now.saturating_duration_since(at).as_secs_f64()),
            None => (Counters::default(), 0.0),
        };
        let mut current = Counters::default();
        let arc = arc.and_then(|t| arc_sizes(&t)).map(|(mut sizes, counts)| {
            sizes["hit_percent"] = json!(before.arc.and_then(|old| hits(old, counts)));
            current.arc = Some(counts);
            sizes
        });
        let memory = memory.and_then(|t| memory_sizes(&t));
        let cpu = stat.and_then(|t| cpu_ticks(&t)).map(|ticks| {
            current.cpu = Some(ticks);
            json!({ "busy_percent": before.cpu.and_then(|old| busy(&old, &ticks)) })
        });
        let links = links.and_then(|t| hardware(&t));
        let net = net.and_then(|t| interfaces(&t)).map(|rows| {
            let rows: Vec<_> = rows
                .into_iter()
                .map(|(name, rx, tx)| {
                    let old = before.net.get(&name);
                    let value = json!({
                        "name": name,
                        "hardware": links.as_ref().ok().and_then(|l| l.get(&name)),
                        "rx_bytes_per_second": old.and_then(|o| rate(o.0, rx, elapsed)),
                        "tx_bytes_per_second": old.and_then(|o| rate(o.1, tx, elapsed)),
                    });
                    current.net.insert(name, (rx, tx));
                    value
                })
                .collect();
            rows
        });
        let disks = block
            .and_then(|b| diskstats.and_then(|d| disks(&d, &b)))
            .map(|rows| {
                let rows: Vec<_> = rows
                    .into_iter()
                    .map(|(name, disk)| {
                        // A replaced device keeps its name but not its number.
                        let old = before.disks.get(&name).filter(|o| o.id == disk.id);
                        let value = json!({
                            "name": name,
                            "hardware": disk.hardware,
                            "read_bytes_per_second": old.and_then(|o| rate(o.read, disk.read, elapsed)),
                            "write_bytes_per_second": old.and_then(|o| rate(o.written, disk.written, elapsed)),
                            "busy_percent": old.and_then(|o| rate(o.busy_ms, disk.busy_ms, elapsed))
                                .map(|ms| (ms as f64 / 10.0).min(100.0)),
                        });
                        current.disks.insert(name, disk);
                        value
                    })
                    .collect();
                rows
            });
        self.previous = Some((now, current));
        let mut sample = json!({
            "observed_at": rfc3339(observed_at),
            "arc": section(arc),
            "memory": section(memory),
            "cpu": section(cpu),
            "pressure": {
                "cpu": section(cpu_psi.and_then(|t| pressure(&t, false))),
                "memory": section(memory_psi.and_then(|t| pressure(&t, true))),
                "io": section(io_psi.and_then(|t| pressure(&t, true))),
            },
            "network": section(net),
            "disks": section(disks),
        });
        sample["now"] = json!(now_values(&sample));
        sample
    }
}

/// The disks of virtual machines would push those of the host out of the limited history.
fn volume(row: &Value) -> bool {
    let name = row["name"].as_str();
    name.is_some_and(|name| name.starts_with("zd"))
}

/// The values a chart follows, by series name. A missing one is a gap, not zero.
/// Names with a colon belong to one device.
fn now_values(sample: &Value) -> BTreeMap<String, f64> {
    let mut now = BTreeMap::new();
    let mut put = |name: &str, value: Option<f64>| {
        if let Some(value) = value {
            now.insert(name.to_owned(), value);
        }
    };
    let number = |path: &str| sample.pointer(path).and_then(Value::as_f64);
    put("cpu", number("/cpu/data/busy_percent"));
    let arc = number("/arc/data/size_bytes");
    put("arc", arc);
    let used = number("/memory/data/total_bytes")
        .zip(number("/memory/data/available_bytes"))
        .map(|(total, available)| total - available);
    // Without the ARC reading its share cannot be told apart.
    put(
        "other",
        used.zip(arc).map(|(used, arc)| (used - arc).max(0.0)),
    );
    for (section, rates) in [
        (
            "disks",
            [
                ("disk_read", "read_bytes_per_second"),
                ("disk_write", "write_bytes_per_second"),
            ],
        ),
        (
            "network",
            [
                ("net_receive", "rx_bytes_per_second"),
                ("net_send", "tx_bytes_per_second"),
            ],
        ),
    ] {
        let Some(rows) = sample[section]["data"].as_array() else {
            continue;
        };
        // Stacked devices repeat the I/O of those below them.
        let mut counted: Vec<_> = rows.iter().filter(|r| r["hardware"] == true).collect();
        // Only a known all-virtual network is a container fallback.
        if section == "network" && rows.iter().all(|r| r["hardware"] == false) {
            counted = rows.iter().collect();
        }
        for (name, field) in rates {
            let known: Vec<_> = counted.iter().filter_map(|r| r[field].as_f64()).collect();
            put(name, (!known.is_empty()).then(|| known.iter().sum()));
            for row in rows.iter().filter(|row| !volume(row)) {
                if let Some(device) = row["name"].as_str() {
                    put(&format!("{name}:{device}"), row[field].as_f64());
                }
            }
        }
    }
    for row in sample["disks"]["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| !volume(row))
    {
        if let (Some(name), Some(busy)) = (row["name"].as_str(), row["busy_percent"].as_f64()) {
            put(&format!("busy:{name}"), Some(busy));
        }
    }
    now
}

fn section<T: Serialize>(result: Result<T, ReadError>) -> Value {
    match result {
        Ok(data) => json!({ "data": data }),
        Err(error) => json!({ "error": error }),
    }
}

/// Bytes per second, or unknown after a reset or without elapsed time.
fn rate(old: u64, new: u64, elapsed: f64) -> Option<u64> {
    let delta = new.checked_sub(old)?;
    (elapsed > 0.0).then(|| (delta as f64 / elapsed) as u64)
}

fn number(text: &str) -> Result<u64, ReadError> {
    text.parse().map_err(|_| ReadError::InvalidOutput)
}

/// Sizes, and hits with all accesses since the module was loaded.
fn arc_sizes(text: &str) -> Result<(Value, (u64, u64)), ReadError> {
    let mut found = BTreeMap::new();
    for line in text.lines().skip(2) {
        let fields: Vec<_> = line.split_whitespace().collect();
        if let [
            name @ ("size" | "c" | "c_max" | "hits" | "iohits" | "misses"),
            _,
            value,
        ] = fields[..]
        {
            found.insert(name, number(value)?);
        }
    }
    let get = |name| found.get(name).copied().ok_or(ReadError::InvalidOutput);
    let sizes = json!({ "size_bytes": get("size")?, "target_bytes": get("c")?, "max_bytes": get("c_max")? });
    let hits = get("hits")?;
    // Reads that joined one already under way; older releases do not count them.
    let joined = found.get("iohits").copied().unwrap_or(0);
    Ok((sizes, (hits, hits + joined + get("misses")?)))
}

/// Hits per access since the previous sample; unknown without any access.
fn hits(old: (u64, u64), new: (u64, u64)) -> Option<f64> {
    let hits = new.0.checked_sub(old.0)?;
    let all = new.1.checked_sub(old.1).filter(|all| *all > 0)?;
    Some((hits as f64 * 1000.0 / all as f64).round() / 10.0)
}

fn memory_sizes(text: &str) -> Result<Value, ReadError> {
    let get = |name: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(name));
        let value = line.and_then(|l| l.trim().strip_suffix(" kB"));
        number(value.ok_or(ReadError::InvalidOutput)?).map(|kib| kib.saturating_mul(1024))
    };
    Ok(json!({ "total_bytes": get("MemTotal:")?, "available_bytes": get("MemAvailable:")? }))
}

/// Interface names and whether hardware backs them.
fn hardware(text: &str) -> Result<BTreeMap<String, bool>, ReadError> {
    text.lines()
        .map(|line| match line.split_once(' ') {
            Some((name, "0")) => Ok((name.to_owned(), false)),
            Some((name, "1")) => Ok((name.to_owned(), true)),
            _ => Err(ReadError::InvalidOutput),
        })
        .collect()
}

/// user, nice, system, idle, iowait, irq, softirq, steal. Guest time is already in user.
fn cpu_ticks(text: &str) -> Result<[u64; 8], ReadError> {
    let line = text
        .lines()
        .find(|l| l.starts_with("cpu "))
        .ok_or(ReadError::InvalidOutput)?;
    let fields: Vec<_> = line.split_whitespace().skip(1).collect();
    if fields.len() < 8 {
        return Err(ReadError::InvalidOutput);
    }
    let mut ticks = [0; 8];
    for (tick, field) in ticks.iter_mut().zip(fields) {
        *tick = number(field)?;
    }
    Ok(ticks)
}

fn busy(old: &[u64; 8], new: &[u64; 8]) -> Option<f64> {
    let delta: Vec<u64> = old
        .iter()
        .zip(new)
        .map(|(o, n)| n.checked_sub(*o))
        .collect::<Option<_>>()?;
    let total: u64 = delta.iter().sum();
    let idle = delta[3] + delta[4];
    (total > 0).then(|| ((total - idle) as f64 * 1000.0 / total as f64).round() / 10.0)
}

/// `some avg10` and, where the kernel reports stalls of all tasks, `full avg10`.
fn pressure(text: &str, full: bool) -> Result<Value, ReadError> {
    let avg10 = |kind: &str| -> Result<f64, ReadError> {
        let line = text
            .lines()
            .find(|l| l.starts_with(kind))
            .ok_or(ReadError::InvalidOutput)?;
        let value = line
            .split_whitespace()
            .find_map(|f| f.strip_prefix("avg10="))
            .ok_or(ReadError::InvalidOutput)?;
        value
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .ok_or(ReadError::InvalidOutput)
    };
    let some = avg10("some ")?;
    Ok(if full {
        json!({ "some_avg10_percent": some, "full_avg10_percent": avg10("full ")? })
    } else {
        json!({ "some_avg10_percent": some })
    })
}

/// Received and transmitted bytes per interface, without loopback.
fn interfaces(text: &str) -> Result<Vec<(String, u64, u64)>, ReadError> {
    let mut rows = Vec::new();
    for line in text.lines().skip(2) {
        let (name, rest) = line.split_once(':').ok_or(ReadError::InvalidOutput)?;
        let name = name.trim();
        let fields: Vec<_> = rest.split_whitespace().collect();
        if name.is_empty() || fields.len() < 9 {
            return Err(ReadError::InvalidOutput);
        }
        // Loopback carries Zino's own streams and SSH tunnels.
        if name != "lo" {
            rows.push((name.to_owned(), number(fields[0])?, number(fields[8])?));
        }
    }
    Ok(rows)
}

/// Fixed whole devices with I/O since boot. Partitions repeat their disk, and udev
/// reads every device at boot, so floppies and optical drives need the removable flag.
/// Sectors are 512 bytes.
fn disks(text: &str, block: &str) -> Result<Vec<(String, Disk)>, ReadError> {
    let mut whole = BTreeMap::new();
    for line in block.lines() {
        match line.split_whitespace().collect::<Vec<_>>()[..] {
            [name, "0", hardware @ ("0" | "1")] => {
                whole.insert(name, hardware == "1");
            }
            [_, "1", _] => {}
            _ => return Err(ReadError::InvalidOutput),
        }
    }
    let mut rows = Vec::new();
    for line in text.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.len() < 13 {
            return Err(ReadError::InvalidOutput);
        }
        let name = fields[2];
        let read = number(fields[5])?.saturating_mul(512);
        let written = number(fields[9])?.saturating_mul(512);
        if let Some(&hardware) = whole.get(name)
            && read + written > 0
        {
            let disk = Disk {
                id: (number(fields[0])?, number(fields[1])?),
                read,
                written,
                busy_ms: number(fields[12])?,
                hardware,
            };
            rows.push((name.to_owned(), disk));
        }
    }
    Ok(rows)
}

/// The latest sample and the history, shared by every page of one process.
pub struct Metrics {
    latest: watch::Sender<Option<Arc<Value>>>,
    history: Mutex<History>,
    /// Held while the file is written, so that an older state never replaces a newer one.
    saving: tokio::sync::Mutex<()>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            latest: watch::Sender::new(None),
            history: Mutex::default(),
            saving: tokio::sync::Mutex::default(),
        }
    }
}

impl Metrics {
    pub fn subscribe(&self) -> watch::Receiver<Option<Arc<Value>>> {
        self.latest.subscribe()
    }

    pub fn history(&self) -> MutexGuard<'_, History> {
        self.history.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Continue the history that an earlier process saved in `file`.
    pub fn restore(&self, file: &Path) {
        match store::load(file) {
            Ok(Some(history)) => *self.history() = history,
            Ok(None) => {}
            Err(error) => eprintln!(
                "zino: starting with an empty metric history, {} is not usable: {error}",
                file.display()
            ),
        }
    }

    /// Save the history in `file`. A failure is only logged; the next save may succeed.
    pub async fn save(&self, file: &Path) {
        let _turn = self.saving.lock().await;
        let saved = self.history().saved();
        let path = file.to_owned();
        let written = tokio::task::spawn_blocking(move || store::save(&path, &saved)).await;
        if let Err(error) = written.unwrap_or_else(|error| Err(error.into())) {
            eprintln!(
                "zino: cannot save the metric history in {}: {error}",
                file.display()
            );
        }
    }

    /// Save the history until the process ends.
    pub async fn save_regularly(&self, file: &Path) {
        loop {
            tokio::time::sleep(SAVE).await;
            self.save(file).await;
        }
    }

    /// Sample until the process ends, whether or not a page listens.
    pub async fn collect(&self, reader: Arc<dyn Reader>) {
        let mut collector = Collector::default();
        loop {
            let sample = collector.sample(&*reader).await;
            let now = sample["now"]
                .as_object()
                .expect("now is a map of chart values");
            self.history().record(
                unix_now(),
                now.iter().map(|(name, value)| {
                    (name.clone(), value.as_f64().expect("numeric chart value"))
                }),
            );
            self.latest.send_replace(Some(Arc::new(sample)));
            tokio::time::sleep(INTERVAL).await;
        }
    }
}

/// Seconds since the epoch; a clock before it counts as the epoch.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn a_file_or_an_odd_entry_hides_no_interface() {
        let dir = std::env::temp_dir().join(format!("zino-net-{}", std::process::id()));
        fs::create_dir_all(dir.join("devices/nic1/device")).unwrap();
        fs::create_dir_all(dir.join("devices/vmbr0")).unwrap();
        fs::create_dir_all(dir.join("devices/odd")).unwrap();
        // A link to itself makes the question for hardware fail.
        symlink("device", dir.join("devices/odd/device")).unwrap();
        let class = dir.join("net");
        fs::create_dir(&class).unwrap();
        for name in ["nic1", "vmbr0", "odd"] {
            symlink(dir.join("devices").join(name), class.join(name)).unwrap();
        }
        fs::write(class.join("bonding_masters"), "\n").unwrap();
        let found = devices(Source::Interfaces, &class);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, Ok("nic1 1\nvmbr0 0".into()));
    }

    #[test]
    fn rates_need_a_comparable_baseline() {
        assert_eq!(rate(100, 4196, 2.0), Some(2048));
        assert_eq!(rate(100, 100, 2.0), Some(0));
        assert_eq!(rate(200, 100, 2.0), None);
        assert_eq!(rate(100, 200, 0.0), None);
    }
}
