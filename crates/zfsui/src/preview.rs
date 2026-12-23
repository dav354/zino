//! Previews shared by the browser and `zfsui plan`.
//!
//! Native changes use fresh unprivileged readings. File restore uses a scoped
//! helper reading because `serve` cannot see the snapshot's files.

pub(crate) mod clone;
pub(crate) mod create;
pub(crate) mod destructive;
pub(crate) mod files;
pub(crate) mod keys;

use files::FilesReview;
use std::collections::BTreeMap;

use crate::change::{
    CloneSnapshot, Create, Destructive, FileAction, KeyAction, KeyPlan, Passphrase, PropertyChange,
    Row, Setting, Snapshot, in_subtree,
};
use crate::dataset::{self, RestoreReview};
use crate::discovery::pool_features;
use crate::format::iec;
use crate::helper::{DatasetOp, DatasetRequest, Grant, Reason, WithPassphrase};
use crate::host::{Query, Runner, ZFS, ZPOOL};
use crate::maintenance::{self, Observed, Op};
use crate::messages::{describe, source};
use crate::zpool::ReadError;

/// What a preview shows before anything runs.
pub(crate) struct Preview {
    pub(crate) heading: String,
    pub(crate) state_title: &'static str,
    pub(crate) state: Vec<String>,
    pub(crate) message: String,
    /// A risk the operator accepts with Apply.
    pub(crate) warning: Option<&'static str>,
    pub(crate) command: Option<String>,
}

/// Why nothing can be planned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// A required reading failed.
    ReadFailed,
    NotFound,
    /// The input can never be planned.
    Invalid,
    /// The current state does not allow it.
    Conflict,
}

pub(crate) struct Refusal {
    pub(crate) kind: Refused,
    pub(crate) heading: String,
    pub(crate) problem: String,
    /// The observed state, where it explains the refusal.
    pub(crate) state: Vec<String>,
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

fn read_failed(what: &str, error: ReadError) -> Refusal {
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
pub(crate) async fn maintenance(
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
pub(crate) enum Work {
    Create {
        plan: Create,
        preset: create::Preset,
    },
    Key(KeyPlan),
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
                        format!("set {}={v} on {}", plan.setting.name(), plan.dataset)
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

    /// What the helper runs, in order. Only property changes take several requests.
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
            Self::Snapshot(plan) => DatasetOp::Snapshot(plan.clone()),
            Self::Clone(plan) => DatasetOp::Clone(plan.clone()),
            Self::Destructive(plan) => DatasetOp::Destructive(plan.clone()),
            Self::Restore(review) => DatasetOp::Restore(review.plan.clone()),
            Self::Files(review) => DatasetOp::Files(review.work.clone()),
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
            // Sizes keep changing; the work does not depend on them.
            (Self::Files(a), Self::Files(b)) => a.work == b.work,
            (Self::Property(a, then), Self::Property(b, now)) => {
                a == b && then.as_ref().map(|r| &r.work) == now.as_ref().map(|r| &r.work)
            }
            _ => self == other,
        }
    }

    /// The native commands as shell lines, if zfsui runs any that can be shown.
    fn commands(&self) -> Option<String> {
        Some(match self {
            Self::Create { plan, .. } => shell(&plan.args()),
            Self::Snapshot(plan) => shell(&plan.args()),
            Self::Clone(plan) => shell(&plan.args()),
            Self::Destructive(plan) => shell(&plan.args()),
            Self::Key(plan) => keys::commands(plan),
            Self::Files(review) => review.commands().into(),
            Self::Property(plans, rewrite) => {
                let mut lines: Vec<_> = plans.iter().map(|plan| shell(&plan.args())).collect();
                lines.extend(rewrite.iter().map(|review| review.commands().into()));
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
pub(crate) fn shell(args: &[String]) -> String {
    std::iter::once(ZFS)
        .chain(args.iter().map(String::as_str))
        .map(quote)
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/@=_-.:".contains(&b))
    {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

pub(crate) async fn snapshot(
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

pub(crate) use crate::change::PropertyAction as Action;

/// Why `value` cannot be planned, with what the property takes.
pub(crate) fn unsupported(setting: Setting, value: &str) -> String {
    let takes = match setting {
        Setting::Compression => "off, on, lz4 or zstd",
        Setting::Atime => "on or off",
        Setting::Sync => "standard, always or disabled",
        Setting::Recordsize => "a power of two from 512 to 1M",
        _ => "a whole number of bytes, a size such as 500G or 1.5T, or none",
    };
    format!(
        "{value:?} is not a supported value for {}. It takes {takes}.",
        setting.name()
    )
}

/// The settable properties `query` reads, with the default quotas of `dataset` as far as
/// this OpenZFS has them.
pub(crate) async fn readable(
    runner: &impl Runner,
    query: Query,
    dataset: &str,
) -> Result<BTreeMap<String, dataset::Settable>, ReadError> {
    let mut settable = dataset::settable(runner.run(query).await.capture())?;
    if !settable.contains_key(dataset) {
        return Ok(settable);
    }
    let quotas = runner.run(Query::DefaultQuotas(dataset.into())).await;
    match dataset::add_default_quotas(&mut settable, quotas.capture()) {
        // OpenZFS before 2.4 does not know them, so they are not offered.
        Ok(()) | Err(ReadError::UnsupportedOption) => Ok(settable),
        Err(error) => Err(error),
    }
}

/// The settable properties of every dataset, once `dataset` is among them.
pub(crate) async fn settable(
    runner: &impl Runner,
    dataset: &str,
) -> Result<BTreeMap<String, dataset::Settable>, Refusal> {
    let settable = readable(runner, Query::Settable, dataset)
        .await
        .map_err(|e| read_failed("dataset properties", e))?;
    if !settable.contains_key(dataset) {
        return Err(missing(dataset));
    }
    Ok(settable)
}

/// Plan every change of `dataset` from one reading. Among several, those that
/// change nothing are left out.
pub(crate) async fn properties(
    runner: &impl Runner,
    dataset: &str,
    wanted: Vec<(Setting, Action)>,
) -> Result<Vec<PropertyChange>, Refusal> {
    let several = wanted.len() > 1;
    // Among several changes a refusal must say which one it is about.
    let about = |setting: Setting, refusal: Refusal| match several {
        true if !refusal.problem.contains(setting.name()) => Refusal {
            problem: format!("{}: {}", setting.name(), refusal.problem),
            ..refusal
        },
        _ => refusal,
    };
    let mut checked = Vec::new();
    let mut unsupported = Vec::new();
    for (setting, action) in wanted {
        match (supported(setting, action.clone()), action) {
            (Ok(action), _) => checked.push((setting, action)),
            // The form sends back a value in effect that zfsui does not offer.
            (Err(refusal), Action::Set(value)) => {
                unsupported.push((setting, value, about(setting, refusal)));
            }
            (Err(refusal), _) => return Err(about(setting, refusal)),
        }
    }
    let settable = settable(runner, dataset).await?;
    let mut plans = Vec::new();
    let mut unchanged = None;
    for (setting, value, refusal) in unsupported {
        let now = settable[dataset].values.get(&setting);
        if !now.is_some_and(|now| now.source == dataset::Source::Local && now.value == value) {
            return Err(refusal);
        }
        unchanged = Some(Action::Set(value));
    }
    for (setting, action) in checked {
        let plan = property(&settable, dataset, setting, action).map_err(|r| about(setting, r))?;
        if plan.changes() {
            plans.push(plan);
        } else {
            unchanged = Some(plan.action);
        }
    }
    if plans.is_empty() {
        let text = match unchanged {
            Some(Action::Reset) => "There are no local overrides to reset. Nothing was planned.",
            Some(_) => "The dataset already has this value and source. Nothing was planned.",
            None => "No change was chosen. Nothing was planned.",
        };
        return Err(refuse(Refused::Conflict, text.into()));
    }
    Ok(plans)
}

/// The action with a canonical value, if `setting` allows it.
fn supported(setting: Setting, action: Action) -> Result<Action, Refusal> {
    let bad = |text: String| refuse(Refused::Invalid, text);
    Ok(match action {
        Action::Set(v) => Action::Set(
            setting
                .canonical(&v)
                .ok_or_else(|| bad(unsupported(setting, &v)))?,
        ),
        Action::Inherit | Action::Reset if !setting.inheritable() => {
            return Err(bad(format!(
                "{} is cleared with none, never inherited.",
                setting.name()
            )));
        }
        inherited => inherited,
    })
}

fn property(
    settable: &BTreeMap<String, dataset::Settable>,
    dataset: &str,
    setting: Setting,
    action: Action,
) -> Result<PropertyChange, Refusal> {
    let plan = PropertyChange::plan(settable, dataset, setting, action).ok_or_else(|| {
        refuse(
            Refused::Invalid,
            match setting.sourceless() {
                true => format!("{} needs a filesystem and OpenZFS 2.4.", setting.name()),
                false => format!("{} does not apply to this dataset type.", setting.name()),
            },
        )
    })?;
    if plan.ambiguous() {
        return Err(refuse(
            Refused::Conflict,
            "A received or temporary value affects this property. zfsui does not guess the outcome. Nothing was planned.".into(),
        ));
    }
    Ok(plan)
}

/// Pool checks for a property change: read-only import, features, first use.
async fn pool_notes(runner: &impl Runner, work: &Work) -> Result<Vec<String>, Refusal> {
    let required = match work {
        Work::Snapshot(_) | Work::Restore(_) => return Ok(Vec::new()),
        Work::Create { plan, .. } => plan.features(),
        Work::Clone(_) | Work::Destructive(_) | Work::Key(_) => Vec::new(),
        Work::Files(review) => match &review.work.action {
            FileAction::Recordsize(size) => Setting::Recordsize.feature(size).into_iter().collect(),
            FileAction::Rewrite => Vec::new(),
        },
        Work::Property(plans, _) => plans
            .iter()
            .filter_map(|plan| plan.setting.feature(plan.action.value()?))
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
    let mut notes = Vec::new();
    for f in required {
        match pool.flags.get(f).map(String::as_str) {
            Some("active") => (),
            Some("enabled") => notes.push(format!(
                "This first use activates the enabled pool feature {f}. Older OpenZFS releases may then refuse to import the pool read-write."
            )),
            _ => return Err(conflict(format!(
                "The pool feature {f} is not enabled. zfsui never enables features. Nothing was planned."
            ))),
        }
    }
    Ok(notes)
}

/// The preview of a planned dataset change, after the pool checks.
pub(crate) async fn change(runner: &impl Runner, work: &Work) -> Result<Preview, Refusal> {
    let heading = format!("Review: {}", work.label());
    let notes = pool_notes(runner, work).await.map_err(|r| Refusal {
        heading: heading.clone(),
        ..r
    })?;
    Ok(Preview {
        heading,
        state_title: "Effect",
        state: effect(work),
        message: std::iter::once(explain(work))
            .chain(notes)
            .collect::<Vec<_>>()
            .join(" "),
        warning: warning(work),
        command: work.commands(),
    })
}

pub(crate) fn shown(setting: Setting, row: &Row) -> String {
    let value = match setting {
        limit if !limit.inheritable() && row.value == "0" => "none".into(),
        Setting::Compression | Setting::Atime | Setting::Sync => row.value.clone(),
        _ => row
            .value
            .parse()
            .map_or(row.value.clone(), |n| format!("{} ({n} bytes)", iec(n))),
    };
    format!("{value} ({})", source(&row.source))
}

/// One line per dataset the change touches or depends on.
fn effect(work: &Work) -> Vec<String> {
    match work {
        Work::Create { plan, preset } => create::effect(plan, *preset),
        Work::Key(plan) => keys::effect(plan),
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

fn property_effect(plan: &PropertyChange) -> Vec<String> {
    let setting = plan.setting;
    let mut lines = Vec::new();
    if let Some(target) = plan.target() {
        let (value, source) = plan.expected();
        let after = Row {
            value: value.unwrap_or_else(|| "the default value".into()),
            source,
            ..target.clone()
        };
        let expected = shown(setting, &after);
        if plan.action == Action::Reset {
            return plan
                .subtree()
                .map(|row| format!("{}: {} → {expected}", row.name, shown(setting, row)))
                .collect();
        }
        lines.push(format!(
            "{}: {} → {expected}",
            plan.dataset,
            shown(setting, target)
        ));
    }
    let affected = plan.affected();
    for row in plan
        .rows
        .iter()
        .filter(|r| r.name != plan.dataset && in_subtree(&r.name, &plan.dataset))
    {
        let note = if affected.contains(&row) {
            "follows the change"
        } else if setting.inheritable() {
            "unchanged, keeps its own value"
        } else {
            "unchanged"
        };
        lines.push(format!("{}: {}, {note}", row.name, shown(setting, row)));
    }
    lines
}

fn explain(work: &Work) -> String {
    match work {
        Work::Create { plan, .. } if plan.volume.is_some() => "OpenZFS reserves space for the volume. The block size cannot be changed after writing data.".into(),
        Work::Create { plan, .. } if plan.encrypted => "Enter the new passphrase at Apply. Losing the passphrase means losing access to the data. Inherited properties follow future changes on the parent.".into(),
        Work::Create { .. } => "Only explicit choices are set locally. Inherited properties follow future changes on the parent.".into(),
        Work::Key(plan) => keys::explain(plan).into(),
        Work::Destructive(plan) => destructive::explain(plan),
        Work::Restore(_) => "The helper verifies the copy and only then creates the new name. An existing file is never replaced. Owner, group, mode and modification time are kept; extended attributes, ACLs and sparse regions are not preserved.".into(),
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

fn property_meaning(plan: &PropertyChange) -> String {
    let effect = match plan.setting {
        Setting::Compression => {
            "Only data written afterwards uses the new compression; existing blocks are not recompressed."
        }
        Setting::Atime => "Controls whether reads update file access times.",
        Setting::Sync => {
            "Decides when a write that a program wants on stable storage counts as done. It takes effect at once, also for open files."
        }
        Setting::Recordsize => {
            "Applies to files created afterwards; existing files keep their record size."
        }
        Setting::Quota => {
            "A hard limit on the space this dataset, its descendants and their snapshots can use. Writes fail once it is reached."
        }
        Setting::Reservation => {
            "Guarantees space to this dataset and its descendants. It counts against the pool and ancestor quotas, and differs from refreservation."
        }
        Setting::DefaultUserQuota => {
            "Limits the space each user can own in this filesystem, except users with a quota of their own. Child datasets have their own limits."
        }
        Setting::DefaultGroupQuota => {
            "Limits the space each group can own in this filesystem, except groups with a quota of their own. Child datasets have their own limits."
        }
    };
    match plan.action.value() {
        Some("none") if plan.setting.sourceless() => format!("{effect} none removes it."),
        Some("none") => {
            format!("{effect} none removes it; OpenZFS then reports a local value of 0.")
        }
        _ => effect.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_spaces_are_quoted_for_display() {
        let args = vec!["snapshot".into(), "--".into(), "tank/my data@daily".into()];
        assert_eq!(
            shell(&args),
            "/usr/sbin/zfs snapshot -- 'tank/my data@daily'"
        );
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote(""), "''");
    }
}
