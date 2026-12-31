//! Scrub and TRIM operations shared by `serve` and the helper (ADR 0022).
//!
//! Both sides compute the same [`Observed`] state from `zpool status -jpt`.
//! A plan carries the state it was built from; the helper refuses it when
//! its own root reading differs. This module never executes commands.

use serde::{Deserialize, Serialize};

use crate::task::{self, Kind, State, Task};
use crate::zpool::{Capture, ReadError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Op {
    #[serde(rename = "scrub.start")]
    ScrubStart,
    /// Reads only the blocks with known errors.
    #[serde(rename = "scrub.errors")]
    ScrubErrors,
    #[serde(rename = "scrub.pause")]
    ScrubPause,
    #[serde(rename = "scrub.stop")]
    ScrubStop,
    #[serde(rename = "trim.start")]
    TrimStart,
    #[serde(rename = "trim.suspend")]
    TrimSuspend,
    #[serde(rename = "trim.cancel")]
    TrimCancel,
}

pub const OPS: [Op; 7] = [
    Op::ScrubStart,
    Op::ScrubErrors,
    Op::ScrubPause,
    Op::ScrubStop,
    Op::TrimStart,
    Op::TrimSuspend,
    Op::TrimCancel,
];

/// The scan zpool reports for a pool: a scrub or a resilver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scan {
    pub kind: Kind,
    pub id: String,
    pub state: State,
}

/// The part of native state an operation depends on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observed {
    /// A string, like every GUID in the API.
    pub guid: String,
    pub scan: Option<Scan>,
    pub trim: Option<State>,
    /// Whether the pool lists data errors. Their number changes while a scan runs.
    pub damaged: bool,
}

/// The state of `pool`, or `None` if it is not imported.
pub fn observe(capture: Capture<'_>, pool: &str) -> Result<Option<Observed>, ReadError> {
    let found = task::pools(capture)?.remove(pool).transpose()?;
    Ok(found.map(|p| summarize(p.guid, &p.tasks, p.facts.damaged)))
}

/// The state from one pool's tasks, e.g. those the shared sampler holds.
/// A sequential rebuild counts before the scan that ran earlier.
pub fn summarize(guid: u64, tasks: &[Task], damaged: bool) -> Observed {
    let scan = tasks
        .iter()
        .filter(|t| matches!(t.kind, Kind::Scrub | Kind::Resilver))
        .max_by_key(|t| {
            t.kind == Kind::Resilver && (t.state.is_active() || t.state == State::Unknown)
        })
        .map(|t| Scan {
            kind: t.kind,
            id: t.id.clone(),
            state: t.state,
        });
    let trim = tasks.iter().find(|t| t.kind == Kind::Trim).map(|t| t.state);
    Observed {
        guid: guid.to_string(),
        scan,
        trim,
        damaged,
    }
}

/// Pool names start with a letter and use letters, digits and `_-.:`, so
/// a valid name can never be read as an option.
pub fn valid_pool_name(name: &str) -> bool {
    name.len() <= 255
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
}

impl Op {
    /// The native work that begins with this operation, if its task tells when it began.
    /// TRIM does not, and an error scrub has no task of its own.
    pub fn starts(self) -> Option<Kind> {
        match self {
            Self::ScrubStart => Some(Kind::Scrub),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ScrubStart => "scrub.start",
            Self::ScrubErrors => "scrub.errors",
            Self::ScrubPause => "scrub.pause",
            Self::ScrubStop => "scrub.stop",
            Self::TrimStart => "trim.start",
            Self::TrimSuspend => "trim.suspend",
            Self::TrimCancel => "trim.cancel",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        OPS.into_iter().find(|op| op.name() == name)
    }

    /// The button label in this state; `zpool scrub` resumes a paused scrub.
    pub fn label(self, observed: &Observed) -> &'static str {
        let paused = |o: &Observed| scrub_state(o) == Some(State::Paused);
        match self {
            Self::ScrubStart if paused(observed) => "Resume scrub",
            Self::ScrubStart => "Start scrub",
            Self::ScrubErrors => "Scrub damaged files",
            Self::ScrubPause => "Pause scrub",
            Self::ScrubStop => "Stop scrub",
            Self::TrimStart if observed.trim == Some(State::Paused) => "Resume TRIM",
            Self::TrimStart => "Start TRIM",
            Self::TrimSuspend => "Suspend TRIM",
            Self::TrimCancel => "Cancel TRIM",
        }
    }

    /// What applying changes, in one sentence.
    pub fn effect(self) -> &'static str {
        match self {
            Self::ScrubStart => {
                "Reads and verifies all data in the pool; a paused scrub continues where it stopped."
            }
            Self::ScrubErrors => {
                "Reads only the blocks with known errors again and clears those that are fine now. OpenZFS shows its progress in zpool status, not in the task panel."
            }
            Self::ScrubPause => "Stops reading for now; the scrub keeps its progress.",
            Self::ScrubStop => "Cancels the scrub; a new one starts from the beginning.",
            Self::TrimStart => {
                "Tells the devices which blocks are unused; a suspended TRIM continues."
            }
            Self::TrimSuspend => "Stops trimming for now; the TRIM keeps its progress.",
            Self::TrimCancel => "Cancels the TRIM; a new one starts from the beginning.",
        }
    }

    /// Whether native state allows the operation, as the lab observed `zpool`.
    pub fn allowed(self, observed: &Observed) -> bool {
        let scan_busy = observed
            .scan
            .as_ref()
            .is_some_and(|s| s.state.is_active() || s.state == State::Unknown);
        let scrub = scrub_state(observed);
        let trim = observed.trim;
        match self {
            Self::ScrubStart => !scan_busy || scrub == Some(State::Paused),
            // OpenZFS refuses it beside a running or paused scan.
            Self::ScrubErrors => observed.damaged && !scan_busy,
            Self::ScrubPause => scrub == Some(State::Running),
            Self::ScrubStop => scrub.is_some_and(State::is_active),
            Self::TrimStart => !matches!(trim, Some(State::Running | State::Unknown)),
            Self::TrimSuspend => trim == Some(State::Running),
            Self::TrimCancel => trim.is_some_and(State::is_active),
        }
    }

    /// The fixed arguments for `/usr/sbin/zpool`. `--` ends the options.
    pub fn args(self, pool: &str) -> Vec<String> {
        let fixed: &[&str] = match self {
            Self::ScrubStart => &["scrub"],
            Self::ScrubErrors => &["scrub", "-e"],
            Self::ScrubPause => &["scrub", "-p"],
            Self::ScrubStop => &["scrub", "-s"],
            Self::TrimStart => &["trim"],
            Self::TrimSuspend => &["trim", "-s"],
            Self::TrimCancel => &["trim", "-c"],
        };
        let mut args: Vec<String> = fixed.iter().map(|a| (*a).to_owned()).collect();
        args.extend(["--".to_owned(), pool.to_owned()]);
        args
    }
}

/// The state as short lines for a preview, e.g. `Scrub: paused`.
pub fn describe(observed: &Observed) -> Vec<String> {
    let name = |state: State| match state {
        State::Running => "running",
        State::Paused => "paused",
        State::Completed => "completed",
        State::Cancelled => "cancelled",
        State::Unknown => "unknown",
    };
    let scan = match &observed.scan {
        Some(scan) if scan.kind == Kind::Resilver => format!("Resilver: {}", name(scan.state)),
        Some(scan) => format!("Scrub: {}", name(scan.state)),
        None => "Scrub: none recorded".into(),
    };
    let trim = observed.trim.map_or("TRIM: none recorded".into(), |t| {
        format!("TRIM: {}", name(t))
    });
    let mut lines = vec![scan, trim];
    if observed.damaged {
        lines.push("Data errors: found".into());
    }
    lines
}

fn scrub_state(observed: &Observed) -> Option<State> {
    observed
        .scan
        .as_ref()
        .filter(|s| s.kind == Kind::Scrub)
        .map(|s| s.state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(scan: Option<(Kind, State)>, trim: Option<State>) -> Observed {
        Observed {
            guid: "1".into(),
            scan: scan.map(|(kind, state)| Scan {
                kind,
                id: "x".into(),
                state,
            }),
            trim,
            damaged: false,
        }
    }

    #[test]
    fn damaged_files_are_scrubbed_only_beside_no_other_scan() {
        let damaged = |scan| Observed {
            damaged: true,
            ..with(scan, None)
        };
        let allowed = |o: &Observed| Op::ScrubErrors.allowed(o);
        assert!(!allowed(&with(Some((Kind::Scrub, State::Completed)), None)));
        assert!(allowed(&damaged(None)));
        assert!(allowed(&damaged(Some((Kind::Scrub, State::Completed)))));
        for state in [State::Running, State::Paused, State::Unknown] {
            assert!(!allowed(&damaged(Some((Kind::Scrub, state)))), "{state:?}");
        }
        assert!(!allowed(&damaged(Some((Kind::Resilver, State::Running)))));
        assert_eq!(Op::ScrubErrors.args("tank"), ["scrub", "-e", "--", "tank"]);
        assert_eq!(
            describe(&damaged(None)).last().unwrap(),
            "Data errors: found"
        );
    }

    #[test]
    fn operations_follow_native_state() {
        let idle = with(None, None);
        let running = with(Some((Kind::Scrub, State::Running)), None);
        let paused = with(Some((Kind::Scrub, State::Paused)), None);
        let resilver = with(Some((Kind::Resilver, State::Running)), None);
        let trimming = with(None, Some(State::Running));
        let suspended = with(None, Some(State::Paused));
        let allowed = |o: &Observed| {
            OPS.into_iter()
                .filter(|op| op.allowed(o))
                .collect::<Vec<_>>()
        };
        assert_eq!(allowed(&idle), [Op::ScrubStart, Op::TrimStart]);
        assert_eq!(
            allowed(&running),
            [Op::ScrubPause, Op::ScrubStop, Op::TrimStart]
        );
        assert_eq!(
            allowed(&paused),
            [Op::ScrubStart, Op::ScrubStop, Op::TrimStart]
        );
        assert_eq!(
            allowed(&resilver),
            [Op::TrimStart],
            "never pause a resilver"
        );
        assert_eq!(
            allowed(&trimming),
            [Op::ScrubStart, Op::TrimSuspend, Op::TrimCancel]
        );
        assert_eq!(
            allowed(&suspended),
            [Op::ScrubStart, Op::TrimStart, Op::TrimCancel]
        );
        let unknown = with(Some((Kind::Scrub, State::Unknown)), Some(State::Unknown));
        assert!(allowed(&unknown).is_empty());
        assert_eq!(Op::ScrubStart.label(&paused), "Resume scrub");
        assert_eq!(Op::TrimStart.label(&suspended), "Resume TRIM");
    }

    #[test]
    fn names_that_could_be_options_are_invalid() {
        for good in ["tank", "Tank_1", "a-b.c:d"] {
            assert!(valid_pool_name(good), "{good}");
        }
        for bad in [
            "",
            "-h",
            "1tank",
            "tank pool",
            "tank/data",
            "tank;rm",
            "täna",
            "--",
        ] {
            assert!(!valid_pool_name(bad), "{bad}");
        }
        assert_eq!(Op::ScrubPause.args("tank"), ["scrub", "-p", "--", "tank"]);
        assert_eq!(Op::parse("trim.cancel"), Some(Op::TrimCancel));
        assert_eq!(Op::parse("zfs.destroy"), None);
    }
}
