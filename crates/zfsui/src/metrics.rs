//! Current host load from fixed `/proc` and `/sys` files (ADR 0020).
//!
//! One collector per `serve` process runs while a dashboard listens and keeps
//! only the latest sample. Rates need two comparable readings; anything else
//! is unknown, never zero.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::format::rfc3339;
use crate::zpool::ReadError;

/// Time between samples while a dashboard listens.
pub const INTERVAL: Duration = Duration::from_secs(2);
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
    /// Whole block devices from `/sys/block`, one `name removable` pair per line.
    Block,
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
            Self::Block => "/sys/block",
        }
    }
}

/// Reads a [`Source`]. The live implementation is [`Proc`]; tests replay captures.
pub trait Reader: Send + Sync + 'static {
    fn read(&self, source: Source) -> BoxFuture<'_, Result<String, ReadError>>;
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
}

fn read_bounded(source: Source) -> Result<String, ReadError> {
    use std::io::Read;
    if source == Source::Block {
        let mut devices = BTreeMap::new();
        for entry in std::fs::read_dir(source.path()).map_err(io)? {
            if devices.len() == MAX_DEVICES {
                return Err(ReadError::Truncated);
            }
            let entry = entry.map_err(io)?;
            let name = entry.file_name().into_string();
            let name = name.map_err(|_| ReadError::InvalidOutput)?;
            let mut flag = String::new();
            std::fs::File::open(entry.path().join("removable"))
                .map_err(io)?
                .take(16)
                .read_to_string(&mut flag)
                .map_err(io)?;
            devices.insert(name, flag.trim().to_owned());
        }
        let lines: Vec<_> = devices.iter().map(|(n, r)| format!("{n} {r}")).collect();
        return Ok(lines.join("\n"));
    }
    let file = std::fs::File::open(source.path()).map_err(io)?;
    let mut buf = Vec::new();
    file.take(LIMIT as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(io)?;
    if buf.len() > LIMIT {
        return Err(ReadError::Truncated);
    }
    String::from_utf8(buf).map_err(|_| ReadError::InvalidOutput)
}

fn io(error: std::io::Error) -> ReadError {
    match error.kind() {
        std::io::ErrorKind::NotFound => ReadError::Unavailable,
        std::io::ErrorKind::PermissionDenied => ReadError::Denied,
        _ => ReadError::CommandFailed,
    }
}

/// Major, minor, bytes read and bytes written since boot.
type DiskCounters = (u64, u64, u64, u64);

/// Cumulative counters kept between samples to derive rates.
#[derive(Default)]
struct Counters {
    cpu: Option<[u64; 8]>,
    net: BTreeMap<String, (u64, u64)>,
    disks: BTreeMap<String, DiskCounters>,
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
        let (arc, stat, cpu_psi, memory_psi, io_psi, net, diskstats, block) = tokio::join!(
            reader.read(Source::Arc),
            reader.read(Source::Stat),
            reader.read(Source::PressureCpu),
            reader.read(Source::PressureMemory),
            reader.read(Source::PressureIo),
            reader.read(Source::NetDev),
            reader.read(Source::DiskStats),
            reader.read(Source::Block),
        );
        let (before, elapsed) = match self.previous.take() {
            Some((at, counters)) => (counters, now.saturating_duration_since(at).as_secs_f64()),
            None => (Counters::default(), 0.0),
        };
        let mut current = Counters::default();
        let cpu = stat.and_then(|t| cpu_ticks(&t)).map(|ticks| {
            current.cpu = Some(ticks);
            json!({ "busy_percent": before.cpu.and_then(|old| busy(&old, &ticks)) })
        });
        let net = net.and_then(|t| interfaces(&t)).map(|rows| {
            let rows: Vec<_> = rows
                .into_iter()
                .map(|(name, rx, tx)| {
                    let old = before.net.get(&name);
                    let value = json!({
                        "name": name,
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
                    .map(|(name, id @ (major, minor, read, written))| {
                        // A replaced device keeps its name but not its number.
                        let old = before
                            .disks
                            .get(&name)
                            .filter(|o| (o.0, o.1) == (major, minor));
                        let value = json!({
                            "name": name,
                            "zvol": is_zvol(&name),
                            "read_bytes_per_second": old.and_then(|o| rate(o.2, read, elapsed)),
                            "write_bytes_per_second": old.and_then(|o| rate(o.3, written, elapsed)),
                        });
                        current.disks.insert(name, id);
                        value
                    })
                    .collect();
                rows
            });
        self.previous = Some((now, current));
        json!({
            "observed_at": rfc3339(observed_at),
            "arc": section(arc.and_then(|t| arc_sizes(&t))),
            "cpu": section(cpu),
            "pressure": {
                "cpu": section(cpu_psi.and_then(|t| pressure(&t, false))),
                "memory": section(memory_psi.and_then(|t| pressure(&t, true))),
                "io": section(io_psi.and_then(|t| pressure(&t, true))),
            },
            "network": section(net),
            "disks": section(disks),
        })
    }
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

fn arc_sizes(text: &str) -> Result<Value, ReadError> {
    let mut found = BTreeMap::new();
    for line in text.lines().skip(2) {
        let fields: Vec<_> = line.split_whitespace().collect();
        if let [name @ ("size" | "c" | "c_max"), _, value] = fields[..] {
            found.insert(name, number(value)?);
        }
    }
    let get = |name| found.get(name).copied().ok_or(ReadError::InvalidOutput);
    Ok(json!({ "size_bytes": get("size")?, "target_bytes": get("c")?, "max_bytes": get("c_max")? }))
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
        // Loopback carries zfsui's own streams and SSH tunnels.
        if name != "lo" {
            rows.push((name.to_owned(), number(fields[0])?, number(fields[8])?));
        }
    }
    Ok(rows)
}

/// Fixed whole devices with I/O since boot. Partitions repeat their disk, and udev
/// reads every device at boot, so floppies and optical drives need the removable flag.
/// Sectors are 512 bytes.
fn disks(text: &str, block: &str) -> Result<Vec<(String, DiskCounters)>, ReadError> {
    let mut whole = BTreeSet::new();
    for line in block.lines() {
        match line.split_whitespace().collect::<Vec<_>>()[..] {
            [name, "0"] => {
                whole.insert(name);
            }
            [_, "1"] => {}
            _ => return Err(ReadError::InvalidOutput),
        }
    }
    let mut rows = Vec::new();
    for line in text.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.len() < 10 {
            return Err(ReadError::InvalidOutput);
        }
        let name = fields[2];
        let read = number(fields[5])?.saturating_mul(512);
        let written = number(fields[9])?.saturating_mul(512);
        if whole.contains(name) && read + written > 0 {
            let id = (number(fields[0])?, number(fields[1])?, read, written);
            rows.push((name.to_owned(), id));
        }
    }
    Ok(rows)
}

/// OpenZFS names zvol block devices `zd` followed by their minor number.
fn is_zvol(name: &str) -> bool {
    name.strip_prefix("zd")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The latest sample, shared by every dashboard of one process.
pub struct Metrics {
    latest: watch::Sender<Option<Arc<Value>>>,
    sampling: Mutex<bool>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            latest: watch::Sender::new(None),
            sampling: Mutex::new(false),
        }
    }
}

impl Metrics {
    /// Subscribe and start the collector if this is the first dashboard.
    pub fn subscribe(
        self: &Arc<Self>,
        reader: Arc<dyn Reader>,
    ) -> watch::Receiver<Option<Arc<Value>>> {
        let mut sampling = self.lock();
        let rx = self.latest.subscribe();
        if !*sampling {
            *sampling = true;
            tokio::spawn(self.clone().collect(reader));
        }
        rx
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, bool> {
        self.sampling.lock().unwrap_or_else(|p| p.into_inner())
    }

    async fn collect(self: Arc<Self>, reader: Arc<dyn Reader>) {
        // A fresh collector: idle time must not count toward any rate.
        let mut collector = Collector::default();
        loop {
            let sample = collector.sample(&*reader).await;
            self.latest.send_replace(Some(Arc::new(sample)));
            tokio::time::sleep(INTERVAL).await;
            let mut sampling = self.lock();
            if self.latest.receiver_count() == 0 {
                *sampling = false;
                self.latest.send_replace(None);
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_need_a_comparable_baseline() {
        assert_eq!(rate(100, 4196, 2.0), Some(2048));
        assert_eq!(rate(100, 100, 2.0), Some(0));
        assert_eq!(rate(200, 100, 2.0), None);
        assert_eq!(rate(100, 200, 0.0), None);
    }

    #[test]
    fn zvols_are_recognized_by_name() {
        assert!(is_zvol("zd0") && is_zvol("zd16"));
        assert!(!is_zvol("zd") && !is_zvol("zda") && !is_zvol("vdb"));
    }
}
