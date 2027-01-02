//! The dialog that shows a plan and its result.

use askama::Template;
use axum::http::StatusCode;
use axum::response::Response;

use super::calendar::Runs;
use super::nav::{Branch, nav};
use super::{Control, Frame, href, page};
use crate::messages::{Kind, Start, problem};
use crate::workflow::Problem;
use crate::workflow::shares::Entry;
use zino_core::change::Passphrase;
use zino_core::discovery::Discovery;
use zino_core::native::NativeText;

/// A preview, refusal or result of a maintenance operation or dataset change.
pub(crate) struct Outcome {
    pub(crate) heading: String,
    /// Shown as an alert: why nothing ran or what went wrong.
    pub(crate) problem: Option<String>,
    /// The stable code of `problem`, rendered as `data-reason`.
    pub(crate) reason: String,
    /// Quoted below `problem`.
    pub(crate) native: Option<NativeText>,
    pub(crate) message: Option<String>,
    pub(crate) warning: Option<String>,
    pub(crate) pool: String,
    /// Set for a dataset change; links back to the dataset instead of the pool.
    pub(crate) dataset: Option<String>,
    /// Where Apply posts the plan.
    pub(crate) apply: &'static str,
    pub(crate) state_title: &'static str,
    pub(crate) state: Vec<String>,
    pub(crate) command: Option<String>,
    /// Files and their removed and added lines.
    pub(crate) differences: Vec<(String, String)>,
    /// Forms that help with the warning or the change.
    pub(crate) links: Vec<(String, String)>,
    /// What the reviewed draft holds, to take single changes out of it.
    pub(crate) entries: Vec<Entry>,
    /// Offer to discard the draft.
    pub(crate) discard: bool,
    /// When a reviewed schedule runs.
    pub(crate) runs: Option<Runs>,
    /// Offer the review of the draft that belongs to `home`.
    pub(crate) draft: bool,
    /// Where the page belongs if it names neither a pool nor a dataset.
    home: &'static str,
    /// The plan to apply; only a preview has one.
    pub(crate) plan: Option<String>,
    /// The name the operator must type before an irreversible plan runs.
    pub(crate) confirm: Option<String>,
    pub(crate) passphrase: bool,
    pub(crate) repeat_passphrase: bool,
    /// What the page calls it, and its least length.
    pub(crate) secret: (&'static str, usize),
    /// Offer a fresh preview of this operation.
    pub(crate) retry: Option<Control>,
    /// Return to the form with the reviewed values.
    pub(crate) edit: Option<Edit>,
    /// A dataset this change created, linked from its result.
    pub(crate) created: Option<String>,
    /// How far a dataset change got; `None` for a plain reading.
    pub(crate) step: Option<Step>,
}

/// The steps of every reviewed change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Configure,
    Review,
    Result,
}

impl Step {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Configure => "configure",
            Self::Review => "review",
            Self::Result => "result",
        }
    }

    /// Every step with its `aria-current` value.
    pub(super) fn list(self) -> [(&'static str, &'static str); 3] {
        [
            ("Configure", Self::Configure),
            ("Review", Self::Review),
            ("Result", Self::Result),
        ]
        .map(|(label, step)| (label, if step == self { "step" } else { "false" }))
    }
}

/// The values a review was planned from, to open its form again.
pub(crate) struct Edit {
    pub(crate) action: &'static str,
    pub(crate) fields: Vec<(&'static str, String)>,
    /// Those with a name of their own.
    pub(crate) further: Vec<(String, String)>,
}

impl Outcome {
    /// A scrub or TRIM page for `pool`; an empty pool name links nowhere.
    pub(crate) fn pool(pool: &str, heading: impl Into<String>) -> Self {
        Self {
            heading: heading.into(),
            problem: None,
            reason: String::new(),
            native: None,
            message: None,
            warning: None,
            pool: pool.into(),
            dataset: None,
            apply: "/maintenance/apply",
            state_title: "Observed state",
            state: Vec::new(),
            command: None,
            differences: Vec::new(),
            links: Vec::new(),
            entries: Vec::new(),
            discard: false,
            runs: None,
            draft: false,
            home: "/",
            plan: None,
            confirm: None,
            passphrase: false,
            repeat_passphrase: false,
            secret: ("passphrase", Passphrase::MIN_BYTES),
            retry: None,
            edit: None,
            created: None,
            step: None,
        }
    }

    /// A change to the shares of the host.
    pub(crate) fn shares(heading: impl Into<String>) -> Self {
        Self {
            apply: "/shares/apply",
            state_title: "Effect",
            home: "/shares",
            ..Self::pool("", heading)
        }
    }

    /// A change to the settings of the NFS server.
    pub(crate) fn nfsd(heading: impl Into<String>) -> Self {
        Self {
            home: "/shares/nfs",
            ..Self::shares(heading)
        }
    }

    /// A change to the accounts of the host.
    pub(crate) fn accounts(heading: impl Into<String>) -> Self {
        Self {
            home: "/accounts",
            ..Self::shares(heading)
        }
    }

    /// A change to the parameters of the ZFS module.
    pub(crate) fn host(heading: impl Into<String>) -> Self {
        Self {
            apply: "/host/apply",
            home: "/host",
            ..Self::shares(heading)
        }
    }

    /// A change to the timers of `pool`, or of none that is known.
    pub(crate) fn schedules(pool: &str, heading: impl Into<String>) -> Self {
        Self {
            apply: "/schedules/apply",
            state_title: "Effect",
            home: "/schedules",
            ..Self::pool(pool, heading)
        }
    }

    /// Show `problem` about an operation of `kind` on `target`.
    pub(crate) fn notice(&mut self, problem: &Problem, kind: Kind, target: &str, start: Start) {
        self.problem = Some(problem::text(problem, kind, target, start));
        self.reason = problem::code(problem);
        self.native = problem.native().cloned();
    }

    /// A dataset change page that links back to `dataset`.
    pub(crate) fn dataset(dataset: &str, heading: impl Into<String>) -> Self {
        Self {
            dataset: Some(dataset.into()),
            apply: "/changes/apply",
            state_title: "Effect",
            step: Some(Step::Review),
            ..Self::pool(dataset.split('/').next().unwrap_or(dataset), heading)
        }
    }
}

/// Removed and added lines of a file.
pub(crate) fn difference(before: &str, after: &str) -> String {
    let changed = |sign: &str, some: &str, others: &str| -> Vec<String> {
        let changed = some
            .lines()
            .filter(|line| !others.lines().any(|other| other == *line));
        changed.map(|line| format!("{sign} {line}")).collect()
    };
    let removed = changed("-", before, after);
    [removed, changed("+", after, before)].concat().join("\n")
}

#[derive(Template)]
#[template(path = "maintenance.html")]
struct OutcomePage<'a> {
    frame: Frame<'a>,
    nav: Vec<Branch>,
    pool_href: String,
    back_href: String,
    created_href: Option<String>,
    step: Option<Step>,
    outcome: Outcome,
}

pub(crate) fn outcome(
    found: &Discovery,
    mut frame: Frame<'_>,
    status: StatusCode,
    outcome: Outcome,
) -> Response {
    let (selected, back_href) = match &outcome.dataset {
        Some(dataset) => (dataset.as_str(), href("/datasets/", dataset)),
        // A page of its own leads back there, for a pool as well.
        None if outcome.pool.is_empty() || outcome.home != "/" => {
            (outcome.pool.as_str(), outcome.home.into())
        }
        None => (outcome.pool.as_str(), href("/pools/", &outcome.pool)),
    };
    frame.path = back_href.clone();
    let page_data = OutcomePage {
        nav: nav(found, Some(selected), false),
        pool_href: href("/pools/", &outcome.pool),
        back_href,
        created_href: outcome.created.as_deref().map(|n| href("/datasets/", n)),
        step: outcome.step,
        outcome,
        frame,
    };
    page(status, &page_data)
}
