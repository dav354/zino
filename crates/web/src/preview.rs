//! Previews shared by the browser and `zino plan`.
//!
//! Native changes use fresh unprivileged readings. File restore uses a scoped
//! helper reading because `serve` cannot see the snapshot's files.

use std::time::SystemTime;

pub use property::properties;
pub(crate) use property::{display, readable, settable, shown, unsupported};

pub(crate) mod clone;
mod property;

pub(crate) mod create;
pub(crate) mod destructive;
pub(crate) mod files;
pub(crate) mod keys;
pub(crate) mod mountpoint;
use crate::messages::{describe, source};
use files::FilesReview;
use property::{property_effect, property_meaning};

use zino_core::change::{
    CloneSnapshot, Create, Destructive, FileAction, KeyAction, KeyPlan, MountpointChange,
    PHYSICAL_REWRITE, Passphrase, PropertyChange, Setting, Snapshot, in_subtree,
};

use zino_core::dataset::{self, RestoreReview};
use zino_core::discovery::pool_features;
use zino_core::format::{self, iec, quote};
use zino_core::maintenance::{self, Observed, Op};
use zino_core::query::{Query, Runner, ZFS, ZPOOL};
use zino_core::reason::Reason;
use zino_core::zpool::ReadError;
use zino_helper::{DatasetOp, DatasetRequest, Grant, WithPassphrase};
use zino_system::clock;

/// What a preview shows before anything runs.
pub struct Preview {
    pub heading: String,
    pub state_title: &'static str,
    pub state: Vec<String>,
    pub message: String,
    /// A risk the operator accepts with Apply.
    pub warning: Option<String>,
    pub command: Option<String>,
}

/// Why nothing can be planned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// A required reading failed.
    ReadFailed,
    NotFound,
    /// The input can never be planned.
    Invalid,
    /// The current state does not allow it.
    Conflict,
}

pub struct Refusal {
    pub kind: Refused,
    pub heading: String,
    pub problem: String,
    /// The observed state, where it explains the refusal.
    pub state: Vec<String>,
    /// The helper's own reason, if it refused the preview.
    pub(crate) reason: Option<Reason>,
}

pub(crate) fn refuse(kind: Refused, problem: String) -> Refusal {
    Refusal {
        kind,
        heading: "Review".into(),
        problem,
        state: Vec::new(),
        reason: None,
    }
}

pub(crate) fn read_failed(what: &str, error: ReadError) -> Refusal {
    refuse(
        Refused::ReadFailed,
        format!(
            "Could not read {what}: {}. Nothing was planned.",
            describe(error)
        ),
    )
}

fn missing(dataset: &str) -> Refusal {
    refuse(
        Refused::NotFound,
        format!("Dataset {dataset} is not in the current reading. Nothing was planned."),
    )
}

/// A scrub or TRIM operation on `pool`, with the state it was planned from.
pub async fn maintenance(
    runner: &impl Runner,
    op: Op,
    pool: &str,
) -> Result<(Preview, Observed), Refusal> {
    let status = runner.run(Query::TaskStatus).await;
    let observed = match maintenance::observe(status.capture(), pool) {
        Ok(Some(observed)) => observed,
        Ok(None) => {
            return Err(refuse(
                Refused::NotFound,
                format!("Pool {pool} is not imported. Nothing was planned."),
            ));
        }
        Err(error) => return Err(read_failed("pool status", error)),
    };
    let heading = format!("Review: {}", op.label(&observed));
    let state = maintenance::describe(&observed);
    if !op.allowed(&observed) {
        return Err(Refusal {
            heading,
            state,
            ..refuse(
                Refused::Conflict,
                "The current state does not allow this operation. Nothing ran.".into(),
            )
        });
    }
    let preview = Preview {
        heading,
        state_title: "Observed state",
        state,
        message: op.effect().into(),
        warning: None,
        command: Some(format!("{ZPOOL} {}", op.args(pool).join(" "))),
    };
    Ok((preview, observed))
}

/// A reviewed dataset change.
#[derive(Clone, PartialEq, Eq)]
pub enum Work {
    Create {
        plan: Create,
        preset: create::Preset,
    },
    Key(KeyPlan),
    Mountpoint(MountpointChange),
    Snapshot(Snapshot),
    Clone(CloneSnapshot),
    Destructive(Destructive),
    Restore(RestoreReview),
    /// Changes of one dataset; each is a native command of its own. Existing files can be
    /// rewritten afterwards.
    Property(Vec<PropertyChange>, Option<FilesReview>),
    Files(FilesReview),
}

impl Work {
    pub(crate) fn dataset(&self) -> &str {
        match self {
            Self::Create { plan, .. } => &plan.parent.name,
            Self::Key(plan) => &plan.name,
            Self::Mountpoint(plan) => plan.dataset(),
            Self::Snapshot(plan) => &plan.dataset,
            Self::Clone(plan) => &plan.source.name,
            Self::Destructive(plan) => &plan.dataset.name,
            Self::Restore(review) => review.plan.input.names().map_or("", |names| names.dataset),
            Self::Property(plans, _) => plans.first().map_or("", |plan| &plan.dataset),
            Self::Files(review) => &review.work.dataset.name,
        }
    }

    pub(crate) fn kind(&self) -> crate::messages::Kind {
        use crate::messages::Kind;
        match self {
            Self::Create { .. } => Kind::Create,
            Self::Key(_) => Kind::Key,
            Self::Mountpoint(_) => Kind::Mountpoint,
            Self::Snapshot(_) => Kind::Snapshot,
            Self::Clone(_) => Kind::Clone,
            Self::Destructive(_) => Kind::Destructive,
            Self::Restore(_) => Kind::Restore,
            Self::Property(..) => Kind::Property,
            Self::Files(_) => Kind::Files,
        }
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Self::Create { plan, .. } => format!(
                "create {} {}",
                if plan.volume.is_some() {
                    "volume"
                } else if plan.encrypted {
                    "encrypted filesystem"
                } else {
                    "filesystem"
                },
                plan.name
            ),
            Self::Key(plan) => format!("{} on {}", plan.action.label(), plan.name),
            Self::Mountpoint(plan) => format!("move {} to {}", plan.dataset(), plan.target()),
            Self::Clone(plan) => format!("clone {} to {}", plan.snapshot.name, plan.name),
            Self::Destructive(plan) => plan.action.label(),
            Self::Restore(review) => format!(
                "restore {} as {}",
                review.plan.input.path, review.plan.input.name
            ),
            Self::Snapshot(plan) if plan.recursive => {
                format!("snapshot {}@{} and descendants", plan.dataset, plan.name)
            }
            Self::Snapshot(plan) => format!("snapshot {}@{}", plan.dataset, plan.name),
            Self::Property(plans, Some(_)) => format!(
                "{} and rewrite its files",
                Self::Property(plans.clone(), None).label()
            ),
            Self::Files(review) => files::label(&review.work),
            Self::Property(plans, None) => match plans.as_slice() {
                [plan] => match &plan.action {
                    Action::Set(v) => {
                        let (name, value) = (plan.setting.name(), display(plan.setting, v));
                        format!("set {name}={value} on {}", plan.dataset)
                    }
                    Action::Reset => format!(
                        "reset {} on {} and descendants",
                        plan.setting.name(),
                        plan.dataset
                    ),
                    Action::Inherit => {
                        format!("inherit {} on {}", plan.setting.name(), plan.dataset)
                    }
                },
                _ => format!("change {} on {}", names(plans), self.dataset()),
            },
        }
    }

    /// The name to type before Apply, for operations that cannot be undone.
    pub(crate) fn confirm(&self) -> Option<String> {
        match self {
            Self::Create { .. }
            | Self::Key(_)
            | Self::Mountpoint(_)
            | Self::Snapshot(_)
            | Self::Clone(_)
            | Self::Property(..)
            | Self::Files(_)
            | Self::Restore(_) => None,
            Self::Destructive(plan) => Some(plan.action.confirm().into()),
        }
    }

    pub(crate) fn passphrase(&self) -> bool {
        match self {
            Self::Create { plan, .. } => plan.encrypted,
            Self::Key(plan) => plan.needs_passphrase(),
            _ => false,
        }
    }

    pub(crate) fn repeat_passphrase(&self) -> bool {
        self.passphrase() && !matches!(self, Self::Key(plan) if plan.action == KeyAction::Load)
    }

    /// What the helper runs, in order.
    pub(crate) fn requests(
        &self,
        grant: &Grant,
        passphrase: Option<Passphrase>,
    ) -> Vec<DatasetRequest> {
        let op = match self {
            Self::Create { plan, .. } => DatasetOp::Create(WithPassphrase {
                plan: plan.clone(),
                passphrase,
            }),
            Self::Key(plan) => DatasetOp::Key(WithPassphrase {
                plan: plan.clone(),
                passphrase,
            }),
            Self::Mountpoint(plan) => DatasetOp::Mountpoint(plan.clone()),
            Self::Snapshot(plan) => DatasetOp::Snapshot(plan.clone()),
            Self::Clone(plan) => DatasetOp::Clone(plan.clone()),
            Self::Destructive(plan) => DatasetOp::Destructive(plan.clone()),
            Self::Restore(review) => DatasetOp::Restore(review.plan.clone()),
            Self::Files(review) => {
                let snapshot = review.snapshot.clone().map(DatasetOp::Snapshot);
                return snapshot
                    .into_iter()
                    .chain([DatasetOp::Files(review.work.clone())])
                    .map(|op| DatasetRequest::new(grant.clone(), op))
                    .collect();
            }
            Self::Property(plans, rewrite) => {
                let changes = plans.iter().map(|plan| DatasetOp::Property(plan.clone()));
                let files = rewrite
                    .iter()
                    .map(|review| DatasetOp::Files(review.work.clone()));
                return changes
                    .chain(files)
                    .map(|op| DatasetRequest::new(grant.clone(), op))
                    .collect();
            }
        };
        vec![DatasetRequest::new(grant.clone(), op)]
    }

    pub(crate) fn same_plan(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Restore(a), Self::Restore(b)) => a.plan == b.plan,
            // Space usage can change. The reviewed record size is part of the work.
            (Self::Files(a), Self::Files(b)) => a.work == b.work && a.snapshot == b.snapshot,
            (Self::Property(a, then), Self::Property(b, now)) => {
                a == b && then.as_ref().map(|r| &r.work) == now.as_ref().map(|r| &r.work)
            }
            _ => self == other,
        }
    }

    /// The native commands as shell lines, if Zino runs any that can be shown.
    fn commands(&self) -> Option<String> {
        Some(match self {
            Self::Create { plan, .. } => shell(&plan.args()),
            Self::Snapshot(plan) => shell(&plan.args()),
            Self::Clone(plan) => shell(&plan.args()),
            Self::Destructive(plan) => shell(&plan.args()),
            Self::Key(plan) => keys::commands(plan),
            Self::Mountpoint(plan) => shell(&plan.args()),
            Self::Files(review) => return review.commands(),
            Self::Property(plans, rewrite) => {
                let mut lines: Vec<_> = plans.iter().map(|plan| shell(&plan.args())).collect();
                lines.extend(rewrite.iter().filter_map(FilesReview::commands));
                lines.join("\n")
            }
            Self::Restore(_) => return None,
        })
    }
}

/// `a`, `a and b` or `a, b and c`.
pub(crate) fn listed(items: &[&str]) -> String {
    match items {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => items.concat(),
    }
}

/// The properties `plans` change, in order.
fn names(plans: &[PropertyChange]) -> String {
    let names: Vec<_> = plans.iter().map(|plan| plan.setting.name()).collect();
    listed(&names)
}

/// Display argv as a shell line that can be pasted.
pub(crate) fn shell(args: &[impl AsRef<str>]) -> String {
    command(ZFS, args)
}

fn command(program: &str, args: &[impl AsRef<str>]) -> String {
    std::iter::once(program)
        .chain(args.iter().map(AsRef::as_ref))
        .map(quote)
        .collect::<Vec<_>>()
        .join(" ")
}

pub async fn snapshot(
    runner: &impl Runner,
    dataset: &str,
    recursive: bool,
    name: &str,
) -> Result<Snapshot, Refusal> {
    let listed = dataset::list(runner.run(Query::DatasetList).await.capture())
        .map_err(|e| read_failed("datasets", e))?;
    if !listed.contains_key(dataset) {
        return Err(missing(dataset));
    }
    let plan = Snapshot::plan(&listed, dataset, recursive, name).ok_or_else(|| refuse(
        Refused::Invalid,
        "A snapshot name uses letters, digits, spaces and _-.: only, does not start with -, and keeps every full name within 255 characters.".into(),
    ))?;
    let query = if recursive {
        Query::SnapshotTree(dataset.into())
    } else {
        Query::Snapshots(dataset.into())
    };
    let existing = dataset::snapshots(runner.run(query).await.capture(), dataset, recursive)
        .map_err(|e| read_failed("snapshots", e))?;
    let taken: Vec<_> = plan
        .names()
        .into_iter()
        .filter(|n| existing.contains_key(n))
        .collect();
    if !taken.is_empty() {
        return Err(refuse(
            Refused::Conflict,
            format!("Already exists: {}. Nothing was planned.", taken.join(", ")),
        ));
    }
    Ok(plan)
}

/// A new name for a snapshot of `dataset`, after the clock of the host. A name with a time also
/// becomes a former version on Windows.
pub(crate) async fn snapshot_name(runner: &impl Runner, dataset: &str) -> String {
    let Some(now) = clock::local(SystemTime::now()) else {
        return String::new();
    };
    let clock::Local {
        year,
        month,
        day,
        hour,
        minute,
    } = now;
    let name = format!("manual-{year}-{month:02}-{day:02}-{hour:02}{minute:02}");
    let query = Query::Snapshots(dataset.into());
    // The review checks the name again, so an unreadable list hides nothing here.
    let existing = dataset::snapshots(runner.run(query).await.capture(), dataset, false);
    let existing = existing.unwrap_or_default();
    let more = (2..).map(|n| format!("{name}-{n}"));
    let free = |name: &String| !existing.contains_key(&format!("{dataset}@{name}"));
    std::iter::once(name.clone())
        .chain(more)
        .find(free)
        .unwrap_or_default()
}

pub use zino_core::change::PropertyAction as Action;

/// The pool feature that rewriting files uses, if any.
fn physical(review: &files::FilesReview) -> impl Iterator<Item = &'static str> {
    review.work.physical.then_some(PHYSICAL_REWRITE).into_iter()
}

/// The record size that a change sets, in bytes.
fn record_size(work: &Work) -> Option<u64> {
    let value = match work {
        Work::Create { plan, .. } => {
            let mut chosen = plan.properties.iter();
            let (_, size) = chosen.find(|(setting, _)| *setting == Setting::Recordsize)?;
            size
        }
        Work::Property(plans, _) => {
            let mut plans = plans.iter();
            let plan = plans.find(|plan| plan.setting == Setting::Recordsize)?;
            plan.action.value()?
        }
        Work::Files(review) => match &review.work.action {
            FileAction::Recordsize(size) => size,
            _ => return None,
        },
        _ => return None,
    };
    value.parse().ok()
}

/// Pool checks for a property change: read-only import, features, first use.
async fn pool_notes(runner: &impl Runner, work: &Work) -> Result<Vec<String>, Refusal> {
    let required = match work {
        Work::Snapshot(_) | Work::Restore(_) => return Ok(Vec::new()),
        Work::Create { plan, .. } => plan.features(),
        Work::Clone(_) | Work::Destructive(_) | Work::Key(_) | Work::Mountpoint(_) => Vec::new(),
        Work::Files(review) => match &review.work.action {
            FileAction::Recordsize(size) => Setting::Recordsize.feature(size).into_iter().collect(),
            FileAction::Rewrite => physical(review).collect(),
            FileAction::Permissions(_) => Vec::new(),
        },
        Work::Property(plans, rewrite) => plans
            .iter()
            .filter_map(|plan| plan.setting.feature(plan.action.value()?))
            .chain(rewrite.iter().flat_map(physical))
            .collect(),
    };
    let features = pool_features(runner.run(Query::PoolFeatures).await.capture(), None)
        .map_err(|e| read_failed("pool features", e))?;
    let name = work.dataset().split('/').next().unwrap_or(work.dataset());
    let pool = features.values().find(|f| f.name == name).ok_or_else(|| {
        refuse(
            Refused::NotFound,
            format!("Pool {name} is not imported. Nothing was planned."),
        )
    })?;
    let conflict = |text: String| refuse(Refused::Conflict, text);
    if pool.readonly.as_deref() != Some("off") {
        return Err(conflict(
            "The pool is imported read-only. Nothing was planned.".into(),
        ));
    }
    if let (Some(size), Some(largest)) = (record_size(work), runner.max_recordsize())
        && size > largest
    {
        let largest = format::size(largest);
        return Err(conflict(format!(
            "This host allows record sizes up to {largest}. Nothing was planned."
        )));
    }
    let mut notes = Vec::new();
    for f in required {
        match pool.flags.get(f).map(String::as_str) {
            Some("active") => (),
            Some("enabled") => notes.push(format!(
                "This first use activates the enabled pool feature {f}. Older OpenZFS releases may then refuse to import the pool read-write."
            )),
            _ => return Err(conflict(format!(
                "The pool feature {f} is not enabled. Zino never enables features. Nothing was planned."
            ))),
        }
    }
    Ok(notes)
}

/// The preview of a planned dataset change, after the pool checks.
pub async fn change(runner: &impl Runner, work: &Work) -> Result<Preview, Refusal> {
    let heading = format!("Review: {}", work.label());
    let notes = pool_notes(runner, work).await.map_err(|r| Refusal {
        heading: heading.clone(),
        ..r
    })?;
    let lost = match work {
        Work::Clone(plan) => clone::warning(runner, plan).await?,
        _ => None,
    };
    let children = match work {
        Work::Destructive(plan) => destructive::children(runner, plan).await,
        _ => None,
    };
    let policy = match work {
        Work::Destructive(plan) => destructive::policy(runner, plan).await,
        _ => None,
    };
    let running = touches_programs(work).then(|| running_system(runner, work.dataset()));
    let warnings = [running.flatten(), lost, warning(work).map(str::to_owned)];
    let warnings: Vec<_> = warnings.into_iter().flatten().collect();
    Ok(Preview {
        heading,
        state_title: "Effect",
        state: effect(work)
            .into_iter()
            .chain(children)
            .chain(policy)
            .collect(),
        message: std::iter::once(explain(work))
            .chain(notes)
            .collect::<Vec<_>>()
            .join(" "),
        warning: (!warnings.is_empty()).then(|| warnings.join(" ")),
        command: work.commands(),
    })
}

/// One line per dataset the change touches or depends on.
fn effect(work: &Work) -> Vec<String> {
    match work {
        Work::Create { plan, preset } => create::effect(plan, *preset),
        Work::Key(plan) => keys::effect(plan),
        Work::Mountpoint(plan) => mountpoint::effect(plan),
        Work::Snapshot(plan) => plan.names(),
        Work::Destructive(plan) => destructive::effect(plan),
        Work::Restore(review) => {
            let input = &review.plan.input;
            let file = &review.plan.file;
            let target = input.path.rsplit_once('/').map_or_else(
                || input.name.clone(),
                |(dir, _)| format!("{dir}/{}", input.name),
            );
            vec![
                format!("Snapshot: {}", input.snapshot),
                format!("Source: {}", input.path),
                format!("Target in the live filesystem: {target}"),
                format!("Size: {} ({} bytes)", iec(file.bytes), file.bytes),
                format!("Available: {}", iec(review.available_bytes)),
                format!(
                    "Owner and group: {}:{}, mode {:04o}",
                    file.uid, file.gid, file.mode
                ),
            ]
        }
        Work::Clone(plan) => vec![
            format!("New dataset: {}", plan.name),
            format!("Origin: {}", plan.snapshot.name),
        ],
        Work::Files(review) => review.effect(),
        Work::Property(plans, Some(review)) => {
            let mut lines = effect(&Work::Property(plans.clone(), None));
            lines.extend(review.effect());
            lines
        }
        Work::Property(plans, None) => match plans.as_slice() {
            [plan] => property_effect(plan),
            _ => plans
                .iter()
                .flat_map(|plan| {
                    let name = plan.setting.name();
                    let lines = property_effect(plan).into_iter();
                    lines.map(move |line| format!("{name} of {line}"))
                })
                .collect(),
        },
    }
}

fn explain(work: &Work) -> String {
    match work {
        Work::Create { plan, .. } if plan.volume.is_some() => "OpenZFS reserves space for the volume. The block size cannot be changed after writing data.".into(),
        Work::Create { plan, .. } if plan.encrypted => "Enter the new passphrase at Apply. After every restart of the host the filesystem stays locked until you load its key again. Losing the passphrase means losing access to the data. Inherited properties follow future changes on the parent.".into(),
        Work::Create { .. } => "Only explicit choices are set locally. Inherited properties follow future changes on the parent.".into(),
        Work::Key(plan) => keys::explain(plan).into(),
        Work::Mountpoint(_) => "Programs that use the old path no longer find the files. If one still uses them, nothing moves.".into(),
        Work::Destructive(plan) => destructive::explain(plan),
        Work::Restore(_) => "The helper verifies the copy and only then creates the new name. An existing file is never replaced. Owner, group, mode and modification time are kept; extended attributes, ACLs and sparse regions are not preserved. If the file has an ACL, the mode above is reduced so that nobody gets more than the ACL allowed.".into(),
        Work::Clone(_) => "The clone is writable and shares blocks with its origin snapshot. The origin cannot be destroyed while the clone depends on it. If the pool already has feature@livelist enabled, cloning activates it; older OpenZFS may then refuse a read-write import.".into(),
        Work::Snapshot(_) => "Snapshots keep the blocks that later writes replace or delete, so their space grows as the data changes. One native command creates all of them or none.".into(),
        Work::Files(review) => review.explain().into(),
        Work::Property(_, Some(review)) => review.explain().into(),
        Work::Property(plans, None) => match plans.as_slice() {
            [plan] => property_meaning(plan),
            _ => {
                let mut parts: Vec<_> = plans
                    .iter()
                    .map(|plan| format!("{}: {}", plan.setting.name(), property_meaning(plan)))
                    .collect();
                parts.push(
                    "The commands run one after another; after a failure the rest do not run."
                        .into(),
                );
                parts.join(" ")
            }
        },
    }
}

/// Whether a change can take files or a setting away from programs that run now.
fn touches_programs(work: &Work) -> bool {
    match work {
        Work::Key(_) | Work::Mountpoint(_) | Work::Property(..) | Work::Files(_) => true,
        Work::Destructive(plan) => !plan.action.only_snapshots(),
        Work::Create { .. } | Work::Snapshot(_) | Work::Clone(_) | Work::Restore(_) => false,
    }
}

/// A plain word before a change of `target` if the host itself runs from it, from a dataset below
/// it or from one above it. Nothing is refused because of that.
pub(crate) fn running_system(runner: &impl Runner, target: &str) -> Option<String> {
    let root = runner.root_dataset()?;
    (in_subtree(&root, target) || in_subtree(target, &root)).then(|| {
        format!("This host runs from {root}. The change can stop programs that run now or keep the host from starting.")
    })
}

/// `sync=disabled`, chosen or inherited, breaks a promise to programs.
fn warning(work: &Work) -> Option<&'static str> {
    let disabled = |setting: &Setting, value: Option<&str>| {
        *setting == Setting::Sync && value == Some("disabled")
    };
    let risky = match work {
        Work::Files(review) => return Some(review.warning()),
        Work::Property(plans, _) => plans
            .iter()
            .any(|plan| disabled(&plan.setting, plan.expected().0.as_deref())),
        Work::Create { plan, .. } => plan
            .properties
            .iter()
            .any(|(setting, value)| disabled(setting, Some(value))),
        _ => false,
    };
    if risky {
        return Some(
            "With sync=disabled, a crash or power failure can lose the last seconds of writes that programs were told are safe. Databases, virtual machines and NFS clients can end up damaged. The pool itself stays consistent.",
        );
    }
    match work {
        Work::Property(_, Some(review)) => Some(review.warning()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_spaces_are_quoted_for_display() {
        let args = ["snapshot", "--", "tank/my data@daily"];
        assert_eq!(
            shell(&args),
            "/usr/sbin/zfs snapshot -- 'tank/my data@daily'"
        );
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote(""), "''");
    }
}
