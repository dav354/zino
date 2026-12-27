//! Averages and peaks of past samples in ring buffers of fixed size (ADR 0037).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Points per range. Together with a month this bounds the memory of one series.
const SLOTS: usize = 120;
/// Device series beyond this number are not kept, so that they cannot use unbounded memory.
/// The few series of the host always have a place.
const MAX_SERIES: usize = 256;
/// Counts changes to the saved form, to [`SLOTS`] and to the steps of a [`Range`].
const FORMAT: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Range {
    Hour,
    SixHours,
    Day,
    Week,
    Month,
}

impl Range {
    pub const ALL: [Self; 5] = [
        Self::Hour,
        Self::SixHours,
        Self::Day,
        Self::Week,
        Self::Month,
    ];

    /// Seconds covered by one point.
    pub fn step(self) -> u64 {
        match self {
            Self::Hour => 30,
            Self::SixHours => 180,
            Self::Day => 720,
            Self::Week => 5040,
            Self::Month => 21600,
        }
    }
}

/// One interval. `index` counts steps since the epoch and tells an old round from the current one.
#[derive(Clone, Copy, Default)]
struct Slot {
    index: u32,
    count: u32,
    average: f32,
    peak: f32,
}

type Series = [[Slot; SLOTS]; Range::ALL.len()];

#[derive(Default)]
pub struct History {
    /// The first reading, in seconds since the epoch.
    since: Option<u64>,
    series: BTreeMap<String, Box<Series>>,
}

/// Index, count, average and peak of a [`Slot`].
type Reading = (u32, u32, f32, f32);

/// The history in a file: per series and range the slots with a reading.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Saved {
    format: u32,
    since: Option<u64>,
    series: BTreeMap<String, [Vec<Reading>; Range::ALL.len()]>,
}

fn index(at: u64, range: Range) -> u32 {
    // Steps of at least 30 seconds fit into 32 bits for thousands of years.
    u32::try_from(at / range.step()).unwrap_or(u32::MAX)
}

/// A series of one device, not of the host.
fn is_device(name: &str) -> bool {
    name.contains(':')
}

impl History {
    pub(super) fn saved(&self) -> Saved {
        let used = |slots: &[Slot; SLOTS]| {
            let used = slots.iter().filter(|slot| slot.count > 0);
            used.map(|s| (s.index, s.count, s.average, s.peak))
                .collect()
        };
        let series = self.series.iter();
        Saved {
            format: FORMAT,
            since: self.since,
            series: series
                .map(|(name, series)| (name.clone(), series.each_ref().map(used)))
                .collect(),
        }
    }

    /// `None` for a file that this version did not write.
    pub(super) fn restored(saved: Saved) -> Option<Self> {
        // The host has far fewer series of its own than there are places for devices.
        if saved.format != FORMAT || saved.series.len() > 2 * MAX_SERIES {
            return None;
        }
        let mut history = Self {
            since: saved.since,
            ..Self::default()
        };
        for (name, ranges) in saved.series {
            let mut series = Box::new([[Slot::default(); SLOTS]; Range::ALL.len()]);
            for (slots, saved) in series.iter_mut().zip(ranges) {
                for (index, count, average, peak) in saved {
                    if count == 0 || !average.is_finite() || !peak.is_finite() {
                        return None;
                    }
                    slots[index as usize % SLOTS] = Slot {
                        index,
                        count,
                        average,
                        peak,
                    };
                }
            }
            history.series.insert(name, series);
        }
        Some(history)
    }

    /// Add one value per series at `at`, in seconds since the epoch.
    pub fn record(&mut self, at: u64, values: impl IntoIterator<Item = (String, f64)>) {
        self.since.get_or_insert(at);
        let mut values: Vec<_> = values.into_iter().collect();
        // Known ones first, so that a new one displaces none that is about to be read.
        values.sort_by_key(|(name, _)| !self.series.contains_key(name));
        for (name, value) in values {
            let new = is_device(&name) && !self.series.contains_key(&name);
            if new && self.series.len() >= MAX_SERIES && !self.make_room(at) {
                continue;
            }
            let series = self
                .series
                .entry(name)
                .or_insert_with(|| Box::new([[Slot::default(); SLOTS]; Range::ALL.len()]));
            let value = value as f32;
            for (range, slots) in Range::ALL.into_iter().zip(series.iter_mut()) {
                let index = index(at, range);
                let slot = &mut slots[index as usize % SLOTS];
                if slot.index != index {
                    *slot = Slot {
                        index,
                        ..Slot::default()
                    };
                }
                slot.count = slot.count.saturating_add(1);
                slot.average += (value - slot.average) / slot.count as f32;
                slot.peak = slot.peak.max(value);
            }
        }
    }

    /// Drop the device whose last reading is the oldest, unless all of them were read just now.
    fn make_room(&mut self, at: u64) -> bool {
        let last = |series: &Series| {
            let slots = series[Range::Hour as usize].iter();
            slots.map(|slot| slot.index).max().unwrap_or_default()
        };
        let devices = self.series.iter().filter(|(name, _)| is_device(name));
        let oldest = devices.map(|(name, series)| (last(series), name)).min();
        let oldest = oldest.filter(|(last, _)| *last < index(at, Range::Hour));
        let Some(name) = oldest.map(|(_, name)| name.clone()) else {
            return false;
        };
        self.series.remove(&name).is_some()
    }

    /// Only slots in the current window, oldest first. Missing readings stay gaps.
    fn slots(&self, name: &str, range: Range, at: u64) -> impl Iterator<Item = Option<Slot>> + '_ {
        let last = index(at, range);
        let slots = self.series.get(name).map(|s| &s[range as usize]);
        (0..SLOTS as u32).rev().map(move |back| {
            let index = last.checked_sub(back)?;
            let slot = slots?[index as usize % SLOTS];
            (slot.index == index && slot.count > 0).then_some(slot)
        })
    }

    pub fn read(&self, name: &str, range: Range, at: u64) -> Vec<Option<(f32, f32)>> {
        self.slots(name, range, at)
            .map(|p| p.map(|s| (s.average, s.peak)))
            .collect()
    }

    /// The series of the whole host, and those of the devices that `wanted` accepts.
    pub fn report(&self, range: Range, at: u64, wanted: impl Fn(&str) -> bool) -> Value {
        let series: serde_json::Map<_, _> = self
            .series
            .keys()
            .filter(|name| {
                name.split_once(':')
                    .is_none_or(|(_, device)| wanted(device))
            })
            .map(|name| {
                let mut sum = 0.0;
                let mut count = 0_u64;
                let round = |v: f64| (v * 10.0).round() / 10.0;
                let (average, peak): (Vec<_>, Vec<_>) = self
                    .slots(name, range, at)
                    .map(|point| {
                        let Some(slot) = point else {
                            return (None, None);
                        };
                        let value = f64::from(slot.average);
                        sum += value * f64::from(slot.count);
                        count += u64::from(slot.count);
                        (Some(round(value)), Some(round(f64::from(slot.peak))))
                    })
                    .unzip();
                let mean = (count > 0).then(|| round(sum / count as f64));
                (
                    name.clone(),
                    json!({ "average": average, "peak": peak, "mean": mean }),
                )
            })
            .collect();
        json!({
            "step_seconds": range.step(),
            // The start of the newest interval, in seconds since the epoch.
            "end": at / range.step() * range.step(),
            "since": self.since,
            "series": series,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A multiple of every step.
    const START: u64 = 21600 * 7 * 12000;

    fn one(history: &mut History, at: u64, value: f64) {
        history.record(at, [("cpu".to_owned(), value)]);
    }

    #[test]
    fn a_short_peak_survives_in_a_long_range() {
        let mut history = History::default();
        for i in 0..360 {
            one(
                &mut history,
                START + i * 2,
                if i == 100 { 90.0 } else { 0.0 },
            );
        }
        let day = history.read("cpu", Range::Day, START + 719);
        let (average, peak) = day.last().unwrap().unwrap();
        assert!((average - 0.25).abs() < 0.001, "{average}");
        assert_eq!(peak, 90.0);
        assert_eq!(day.len(), SLOTS);
        assert_eq!(day.iter().flatten().count(), 1, "nothing before the start");
    }

    #[test]
    fn range_mean_weights_samples_not_intervals() {
        let mut history = History::default();
        one(&mut history, START, 0.0);
        one(&mut history, START + 2, 0.0);
        one(&mut history, START + 60, 90.0);
        let mean = |at| history.report(Range::Hour, at, |_| false)["series"]["cpu"]["mean"].clone();
        assert_eq!(mean(START + 60), 30.0);
        assert_eq!(mean(START + 3600), 90.0);
        assert!(mean(START + 3660).is_null());
    }

    #[test]
    fn missing_readings_stay_a_gap_and_old_rounds_disappear() {
        let mut history = History::default();
        one(&mut history, START, 1.0);
        one(&mut history, START + 90, 4.0);
        let hour = history.read("cpu", Range::Hour, START + 95);
        assert_eq!(
            hour[SLOTS - 4..],
            [Some((1.0, 1.0)), None, None, Some((4.0, 4.0))]
        );
        // One hour later the same places hold nothing current.
        let later = history.read("cpu", Range::Hour, START + 95 + 3600);
        assert_eq!(later.iter().flatten().count(), 0);
        one(&mut history, START + 3600, 7.0);
        let later = history.read("cpu", Range::Hour, START + 3600);
        assert_eq!(later.last().unwrap(), &Some((7.0, 7.0)));
    }

    #[test]
    fn a_clock_set_back_starts_the_affected_intervals_over() {
        let mut history = History::default();
        one(&mut history, START + 3600, 9.0);
        one(&mut history, START, 2.0);
        let hour = history.read("cpu", Range::Hour, START);
        assert_eq!(hour.last().unwrap(), &Some((2.0, 2.0)));
    }

    #[test]
    fn the_number_of_series_is_bounded_and_recovers() {
        let mut history = History::default();
        let names = |prefix: &str| {
            let prefix = prefix.to_owned();
            (0..MAX_SERIES + 10).map(move |i| (format!("{prefix}:{i}"), 1.0))
        };
        history.record(START, names("a"));
        assert_eq!(history.series.len(), MAX_SERIES);
        // All of them were read just now.
        history.record(START, names("b"));
        assert!(!history.series.contains_key("b:0"));
        // One was not read again, so it gives way to one of the new ones.
        let kept: Vec<_> = history.series.keys().cloned().collect();
        let read = |name: &String| (name.clone(), 1.0);
        let next = kept.iter().filter(|name| *name != "a:7").map(read);
        history.record(START + 60, names("b").chain(next));
        assert_eq!(history.series.len(), MAX_SERIES);
        assert!(history.series.contains_key("b:0") && !history.series.contains_key("a:7"));
        assert!(!history.series.contains_key("b:1") && history.series.contains_key("a:0"));
        // After an hour, not only after a month, new devices have replaced the old ones.
        history.record(START + 3600, names("c"));
        assert_eq!(history.series.len(), MAX_SERIES);
        assert!(history.series.keys().all(|name| name.starts_with("c:")));
        history.record(START + 3600, [("cpu".to_owned(), 1.0)]);
        assert!(
            history.series.contains_key("cpu"),
            "devices never displace the host"
        );
    }

    #[test]
    fn a_saved_history_continues_where_it_stopped() {
        let mut before = History::default();
        let sda = ("busy:sda".to_owned(), 0.1);
        before.record(START, [("cpu".into(), 10.0), sda]);
        let text = serde_json::to_string(&before.saved()).unwrap();
        let read = |text: &str| History::restored(serde_json::from_str(text).ok()?);
        let mut after = read(&text).unwrap();
        let report = |history: &History, at| history.report(Range::Hour, at, |_| true);
        assert_eq!(report(&after, START), report(&before, START));
        one(&mut after, START + 2, 20.0);
        one(&mut after, START + 90, 40.0);
        let hour = after.read("cpu", Range::Hour, START + 90);
        assert_eq!(
            hour[SLOTS - 4..],
            [Some((15.0, 20.0)), None, None, Some((40.0, 40.0))]
        );
        assert_eq!(report(&after, START)["since"], START);
        for (from, to) in [
            ("\"format\":1", "\"format\":2"),
            ("\"since\"", "\"other\""),
            (",10.0,", ",1e99,"),
            (",1,10.0,", ",0,10.0,"),
            ("[[", "["),
        ] {
            assert!(text.contains(from), "{from} in {text}");
            assert!(read(&text.replace(from, to)).is_none(), "{from}");
        }
    }

    #[test]
    fn a_file_with_too_many_series_is_refused() {
        let mut saved = History::default().saved();
        let names = (0..=2 * MAX_SERIES).map(|i| (format!("busy:{i}"), Default::default()));
        saved.series.extend(names);
        assert!(History::restored(saved).is_none());
    }

    #[test]
    fn device_series_are_reported_only_on_request() {
        let mut history = History::default();
        let device = |name: &str| (format!("busy:{name}"), 2.0);
        history.record(START, [("cpu".into(), 1.0), device("sda"), device("sdab")]);
        let host = history.report(Range::Hour, START + 5, |_| false);
        assert_eq!(host["end"], START);
        assert_eq!(host["step_seconds"], 30);
        let series = host["series"].as_object().unwrap();
        assert_eq!(series.keys().collect::<Vec<_>>(), ["cpu"]);
        assert_eq!(series["cpu"]["peak"][SLOTS - 1], 1.0);
        let one = history.report(Range::Hour, START + 5, |device| device == "sda");
        let series = one["series"].as_object().unwrap();
        assert_eq!(series.keys().collect::<Vec<_>>(), ["busy:sda", "cpu"]);
        assert_eq!(series["busy:sda"]["peak"][SLOTS - 1], 2.0);
    }
}
