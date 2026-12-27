//! One dispatcher for every dataset operation (ADR 0022, ADR 0023).
//!
//! Each operation lives in its own module and only states what it touches and
//! what the pool must allow. The checks below run the same way for all of them.

mod clone;
mod compare;
mod create;
mod destructive;
mod keys;
mod mountpoint;
mod property;
mod restore;
mod snapshot;

use std::future::Future;
use std::time::Instant;

use super::grants::recheck;
use super::{
    DatasetOp, DatasetRequest, Grant, Grants, Jobs, Payload, Peer, Reason, Response, Restore, Root,
    Writing,
};
use zino_core::change::{FileAction, Passphrase, Setting};
use zino_core::dataset::DatasetName;
use zino_core::query::Query;

/// What the dispatcher checks before an operation runs.
pub(super) struct Needs<'a> {
    /// Every dataset the operation names; each must lie inside the grant.
    pub(super) datasets: Vec<&'a str>,
    /// What the pool must allow; `None` for operations that only read.
    pub(super) pool: Option<PoolNeeds<'a>>,
}

/// A writable pool, plus the values and features a write depends on.
#[derive(Default)]
pub(super) struct PoolNeeds<'a> {
    pub(super) values: Vec<(Setting, &'a str)>,
    pub(super) features: Vec<&'static str>,
}

/// What the socket knows about one request.
#[derive(Clone, Copy)]
pub(super) struct Caller<'a> {
    /// Held by every request that may change native state.
    pub(super) writing: Option<&'a Writing>,
    /// `None` outside a serving helper, which has nobody to do the work.
    pub(super) jobs: Option<&'a Jobs>,
    pub(super) deadline: Instant,
    /// Who asked; a restore publishes only where this account could write.
    pub(super) peer: &'a Peer,
    /// The person behind the peer, as `serve` says.
    pub(super) person: Option<&'a str>,
    pub(super) connected: &'a (dyn Fn() -> bool + Send + Sync),
}

impl<'a> Caller<'a> {
    /// The write lock, right before the first change: someone still waits for it.
    pub(super) fn ready(&self) -> Result<&'a Writing, Reason> {
        let writing = self.writing.ok_or(Reason::LockFailed)?;
        (self.connected)()
            .then_some(writing)
            .ok_or(Reason::NotAllowed)
    }

    /// A caller whose time starts now and who holds no lock yet.
    pub(super) fn new(
        jobs: Option<&'a Jobs>,
        peer: &'a Peer,
        connected: &'a (dyn Fn() -> bool + Send + Sync),
    ) -> Self {
        Self {
            writing: None,
            jobs,
            deadline: Instant::now(),
            peer,
            person: None,
            connected,
        }
    }
}

/// What an operation may use once the dispatcher has checked it.
pub(super) struct Context<'a, R> {
    pub(super) root: &'a R,
    pub(super) grant: &'a Grant,
    pub(super) caller: Caller<'a>,
    pub(super) restore: Restore,
}

impl<R: Root> Context<'_, R> {
    /// Who has to be able to create a restored file, or `None` if root granted it everywhere.
    pub(super) fn restorer(&self) -> Result<Option<Peer>, Reason> {
        match self.restore {
            Restore::AsPeer => Ok(Some(self.caller.peer.clone())),
            Restore::Refused => Err(Reason::RestoreNotGranted),
            Restore::Granted => Ok(None),
        }
    }

    /// Run one native write; without the write lock nothing runs.
    pub(super) async fn zfs(&self, args: Vec<String>, secret: Option<&Passphrase>) -> bool {
        match self.caller.writing {
            Some(lock) => self.root.zfs(args, secret, lock).await,
            None => false,
        }
    }

    pub(super) fn connected(&self) -> bool {
        (self.caller.connected)()
    }
}

pub(super) trait DatasetOperation: Sync {
    /// The datasets and pool capabilities this request needs, or `None` if it is malformed.
    fn needs(&self) -> Option<Needs<'_>>;

    /// Run after every common check passed: own checks, at most one native write and readback.
    fn run<R: Root>(&self, cx: &Context<'_, R>) -> impl Future<Output = Response> + Send;
}

pub(super) async fn datasets(
    root: &impl Root,
    read_only: bool,
    grants: &Grants,
    request: DatasetRequest,
    caller: Caller<'_>,
) -> Response {
    let Some(grant) = request.grant.as_ref() else {
        return match request.op {
            DatasetOp::Job => Response::done(Payload::Job(
                caller.jobs.and_then(|jobs| jobs.status(grants)),
            )),
            _ => scope(root, grants).await,
        };
    };
    let cx = Context {
        root,
        grant,
        caller,
        restore: grants.restore(),
    };
    let checks = Checks { read_only, grants };
    match &request.op {
        // The socket refuses these with a grant.
        DatasetOp::Scope | DatasetOp::Job => Response::refused(Reason::BadRequest),
        DatasetOp::Snapshot(op) => checks.run(op, &cx).await,
        DatasetOp::Property(op) => checks.run(op, &cx).await,
        DatasetOp::Create(op) => checks.run(op, &cx).await,
        DatasetOp::Key(op) => checks.run(op, &cx).await,
        DatasetOp::Mountpoint(op) => checks.run(op, &cx).await,
        DatasetOp::Clone(op) => checks.run(op, &cx).await,
        DatasetOp::Destructive(op) => checks.run(op, &cx).await,
        DatasetOp::Compare(op) => checks.run(op, &cx).await,
        DatasetOp::RestorePreview(op) => checks.run(op, &cx).await,
        DatasetOp::Restore(op) => checks.run(op, &cx).await,
        // Who may use files belongs to the shares (ADR 0047).
        DatasetOp::Files(op)
            if matches!(op.action, FileAction::Permissions(_)) && !grants.shares() =>
        {
            Response::refused(Reason::SharesNotGranted)
        }
        DatasetOp::Files(op) => checks.run(op, &cx).await,
        DatasetOp::StopJob(op) => checks.run(op, &cx).await,
    }
}

/// Every grant, each checked against a fresh reading.
pub(super) async fn scope(root: &impl Root, grants: &Grants) -> Response {
    let mut reason = None;
    for grant in grants.datasets() {
        if let Err(changed) = recheck(root, grant).await {
            reason.get_or_insert(changed);
        }
    }
    Response::answer(reason, Payload::Scope(grants.datasets().to_vec()))
}

struct Checks<'a> {
    read_only: bool,
    grants: &'a Grants,
}

impl Checks<'_> {
    async fn run<R: Root>(&self, op: &impl DatasetOperation, cx: &Context<'_, R>) -> Response {
        match self.check(op, cx).await {
            Ok(()) => op.run(cx).await,
            Err(reason) => Response::refused(reason),
        }
    }

    async fn check<R: Root>(
        &self,
        op: &impl DatasetOperation,
        cx: &Context<'_, R>,
    ) -> Result<(), Reason> {
        if self.read_only {
            return Err(Reason::ReadOnly);
        }
        if !self.grants.holds(cx.grant) {
            return Err(Reason::NotGranted);
        }
        let needs = op.needs().ok_or(Reason::BadRequest)?;
        if needs.datasets.is_empty() {
            return Err(Reason::BadRequest);
        }
        for name in needs.datasets {
            let dataset = DatasetName::parse(name).ok_or(Reason::BadRequest)?;
            if !dataset.within(&cx.grant.name) {
                return Err(Reason::NotGranted);
            }
        }
        recheck(cx.root, cx.grant).await?;
        match needs.pool {
            Some(pool) => pool_allows(cx.root, cx.grant, pool).await,
            None => Ok(()),
        }
    }
}

/// The pool is writable and supports each value without enabling a feature or exceeding the host's record size.
async fn pool_allows(root: &impl Root, grant: &Grant, needs: PoolNeeds<'_>) -> Result<(), Reason> {
    let Ok(features) =
        zino_core::discovery::pool_features(root.read(Query::PoolFeatures).await.capture(), None)
    else {
        return Err(Reason::StatusFailed);
    };
    let Some(pool) = grant
        .pool_guid
        .parse()
        .ok()
        .and_then(|g: u64| features.get(&g))
    else {
        return Err(Reason::ScopeChanged);
    };
    if pool.readonly.as_deref() != Some("off") {
        return Err(Reason::Unsupported);
    }
    let enabled = |feature| {
        matches!(
            pool.flags.get(feature).map(String::as_str),
            Some("enabled" | "active")
        )
    };
    if !needs.features.iter().copied().all(enabled) {
        return Err(Reason::Unsupported);
    }
    for (setting, value) in needs.values {
        if setting
            .feature(value)
            .is_some_and(|feature| !enabled(feature))
        {
            return Err(Reason::Unsupported);
        }
        if setting == Setting::Recordsize
            && root
                .max_recordsize()
                .await
                .is_none_or(|max| value.parse().is_ok_and(|v: u64| v > max))
        {
            return Err(Reason::Unsupported);
        }
    }
    Ok(())
}

/// A write needs a writable pool and nothing else.
pub(super) fn writable<'a>(datasets: Vec<&'a str>) -> Needs<'a> {
    Needs {
        datasets,
        pool: Some(PoolNeeds::default()),
    }
}

/// The result of one native write and the readback that confirms it.
pub(super) fn written(success: bool, verified: bool) -> Response {
    let reason = if !success {
        Some(Reason::CommandFailed)
    } else if !verified {
        Some(Reason::Unverified)
    } else {
        None
    };
    Response::answer(reason, Payload::None)
}
