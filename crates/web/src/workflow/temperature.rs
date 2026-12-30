//! Temperatures of disks and what SMART says against them, through the helper, read while somebody looks (ADR 0041).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

use super::Access;
use super::disk::smart;
use crate::locked;
use zino_core::schedule::selftest::{TESTS, Test};
use zino_core::smart::Smart;

/// How long a reading counts, also one without a value.
const FRESH: Duration = Duration::from_secs(600);

/// What a disk said. Empty if it sleeps or reports nothing.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Reading {
    /// In °C.
    pub(crate) celsius: Option<u64>,
    /// The problems that the page of the disk names.
    pub(crate) findings: Option<String>,
    /// Whether the helper could not read it.
    pub(crate) unread: bool,
}

#[derive(Default)]
pub(crate) struct Temperatures {
    /// By the GUID of the disk.
    known: Mutex<BTreeMap<u64, (Instant, Reading)>>,
    /// Disks whose last answer names a failed self-test. A sleeping one keeps its place.
    failed: Mutex<BTreeSet<(u64, Test)>>,
    /// Held while disks are read, one after the other.
    reading: tokio::sync::Mutex<()>,
    /// Readings that started and did not end yet.
    open: watch::Sender<usize>,
    silent: AtomicBool,
}

impl Temperatures {
    pub(crate) fn keep(&self, guid: u64, smart: &Smart) {
        let reading = match smart {
            Smart::Report(report) => Reading {
                celsius: report.celsius,
                findings: Some(report.findings().join(" ")).filter(|all| !all.is_empty()),
                unread: false,
            },
            _ => Reading::default(),
        };
        self.insert(guid, reading);
        if let Smart::Report(report) = smart {
            let mut failed = locked(&self.failed);
            for test in TESTS {
                match report.test_failed(test) {
                    true => failed.insert((guid, test)),
                    false => failed.remove(&(guid, test)),
                };
            }
        }
    }

    fn insert(&self, guid: u64, reading: Reading) {
        locked(&self.known).insert(guid, (Instant::now(), reading));
    }

    pub(crate) fn test_failed(&self, guid: u64, test: Test) -> bool {
        locked(&self.failed).contains(&(guid, test))
    }

    /// Whether the last reading found no helper.
    pub(crate) fn silent(&self) -> bool {
        self.silent.load(Ordering::Relaxed)
    }

    /// Whether the disk was asked lately, and what it said.
    pub(crate) fn of(&self, guid: u64) -> Option<Reading> {
        let known = locked(&self.known);
        let (at, reading) = known.get(&guid)?;
        (at.elapsed() < FRESH).then(|| reading.clone())
    }

    /// Announce a [`Self::read`], so that nobody finds [`Self::settled`] before it begins.
    pub(crate) fn announce(&self) {
        self.open.send_modify(|open| *open += 1);
    }

    /// Ask the disks that nobody asked lately.
    pub(crate) async fn read(&self, socket: &Path, disks: Vec<(String, u64)>) {
        self.ask(socket, disks).await;
        self.open.send_modify(|open| *open -= 1);
    }

    async fn ask(&self, socket: &Path, disks: Vec<(String, u64)>) {
        let _turn = self.reading.lock().await;
        for (pool, guid) in disks {
            if self.of(guid).is_some() {
                continue;
            }
            let answer = smart(Some(socket), &pool, guid).await;
            let silent = !matches!(answer, Ok(_) | Err(Access::Refused(_)));
            self.silent.store(silent, Ordering::Relaxed);
            match answer {
                Ok(smart) => self.keep(guid, &smart),
                // This disk does not answer; the next one may.
                Err(Access::Refused(_)) => self.insert(
                    guid,
                    Reading {
                        unread: true,
                        ..Reading::default()
                    },
                ),
                // Without a helper no disk does.
                Err(_) => return,
            }
        }
    }

    /// Wait for the readings in progress.
    pub(crate) async fn settled(&self) {
        let _ = self.open.subscribe().wait_for(|open| *open == 0).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zino_core::smart::Report;

    #[tokio::test(start_paused = true)]
    async fn a_reading_counts_for_ten_minutes() {
        let known = Temperatures::default();
        let report = Report {
            celsius: Some(36),
            pending: Some(8),
            ..Report::default()
        };
        known.keep(1, &Smart::Report(Box::new(report)));
        known.keep(2, &Smart::Asleep);
        tokio::time::advance(Duration::from_secs(599)).await;
        let reading = Reading {
            celsius: Some(36),
            findings: Some("8 sectors could not be read. Plan a replacement.".into()),
            unread: false,
        };
        assert_eq!(known.of(1), Some(reading));
        assert_eq!(known.of(2), Some(Reading::default()));
        assert_eq!(known.of(3), None);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!((known.of(1), known.of(2)), (None, None));
    }
}
