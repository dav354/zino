//! Work on files that outlives its request (ADR 0043).
//!
//! One file beside the socket is both the lock and the record. The running native command
//! inherits the lock, so a new helper still sees the job of an earlier one.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use super::datasets::{Caller, Context, DatasetOperation, Needs, PoolNeeds};
use super::grants::{Named, recheck};
use super::socket::{Entry, SOCKET_DIR, printable};
use super::{
    Grant, Grants, Payload, Reason, Response, Root, WriteLock, Writing, files, permissions,
};
use zino_core::acl::Permissions;
use zino_core::change::{
    FileAction, FileWork, FilesBlocked, Job, JobResult, JobStep, PlannedFiles, Setting, in_subtree,
    rewrite_args, rsync_args,
};
use zino_core::dataset::{self, AllProperties, Contents};
use zino_core::native::NativeText;
use zino_core::query::{self, Query};
use zino_system::host::{self, Ended, Native, Secret};
use zino_system::metrics::unix_now;

/// A record always has this size, so that a shorter one leaves nothing of a longer one behind.
const RECORD: usize = 1 << 16;
/// How often a job looks again for something it waits for.
const RETRY: Duration = Duration::from_secs(2);

/// The one job of this host.
pub struct Jobs {
    path: PathBuf,
    queue: mpsc::UnboundedSender<Running>,
    /// The ID of the job that this helper started last.
    own: AtomicU64,
    /// The ID of the job that should stop.
    stop: watch::Sender<u64>,
}

/// A started job. It holds the lock until it is dropped and its last command has ended.
pub struct Running {
    file: File,
    job: Job,
    grant: Grant,
    stop: watch::Receiver<u64>,
    progress: Arc<Progress>,
}

/// What a thread of the helper itself has done to files, and whether it should end.
#[derive(Default)]
pub(super) struct Progress {
    pub(super) changed: AtomicU64,
    pub(super) failed: AtomicU64,
    pub(super) stop: AtomicBool,
}

/// Ends the thread with the job, also when the helper stops.
struct EndsWith(Arc<Progress>);

impl Drop for EndsWith {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

/// Whether a job holds the lock. The test takes it for a moment itself.
fn held(file: &File) -> bool {
    let held = file.try_lock_shared().is_err();
    let _ = file.unlock();
    held
}

/// Take the lock, unless a job holds it. A test by [`held`] is over after a moment.
fn take(file: &File) -> Result<(), Reason> {
    for _ in 0..10 {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
            Err(TryLockError::Error(_)) => return Err(Reason::LockFailed),
        }
    }
    Err(Reason::JobRunning)
}

fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

fn record(file: &File) -> Option<Job> {
    let mut text = [0; RECORD];
    file.read_exact_at(&mut text, 0).ok()?;
    serde_json::from_slice(&text).ok()
}

impl Jobs {
    /// The job file beside `socket`, and the queue that [`work`] takes started jobs from.
    pub(super) fn beside(socket: &Path) -> (Self, mpsc::UnboundedReceiver<Running>) {
        let (queue, started) = mpsc::unbounded_channel();
        let jobs = Self {
            path: socket.with_file_name("job"),
            queue,
            own: AtomicU64::default(),
            stop: watch::Sender::default(),
        };
        (jobs, started)
    }

    /// The running or the last job.
    fn last(&self) -> Option<Job> {
        let file = File::open(&self.path).ok()?;
        let before = record(&file)?;
        let held = held(&file);
        // A job may have ended or started meanwhile. Otherwise nobody saw the end of this one.
        let mut last = record(&file)?;
        if last.result.is_none() && !held && last.id == before.id {
            last.result = Some(JobResult::Unknown);
        }
        Some(last)
    }

    /// The last job, if it concerns a granted dataset.
    pub(super) fn status(&self, grants: &Grants) -> Option<Job> {
        let job = self.last()?;
        let name = &job.work.dataset.name;
        let granted = |named: &Named| in_subtree(name, named.name());
        grants.datasets().iter().any(granted).then_some(job)
    }

    fn begin(&self, work: FileWork, grant: Grant, caller: &Caller<'_>) -> Result<Job, Reason> {
        let file = open(&self.path).map_err(|_| Reason::LockFailed)?;
        take(&file)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let job = Job {
            id: now.map_or(0, |now| now.as_millis() as u64),
            work,
            uid: caller.peer.uid,
            person: caller.person.map(str::to_owned),
            step: JobStep::Preparing,
            changed: 0,
            failed: 0,
            result: None,
            native: None,
            ended_at: None,
        };
        let running = Running {
            file,
            job: job.clone(),
            grant,
            stop: self.stop.subscribe(),
            progress: Arc::default(),
        };
        running.save().map_err(|_| Reason::LockFailed)?;
        self.own.store(job.id, Ordering::SeqCst);
        self.queue.send(running).map_err(|_| Reason::LockFailed)?;
        Ok(job)
    }

    fn stop(&self, stop: &StopJob) -> Result<(), Reason> {
        let last = self
            .last()
            .filter(|last| {
                last.id == stop.id && last.work.dataset == stop.dataset && last.result.is_none()
            })
            .ok_or(Reason::Stale)?;
        if self.own.load(Ordering::SeqCst) != stop.id {
            return Err(Reason::EarlierHelper);
        }
        if last.step == JobStep::Swapping {
            return Err(Reason::Swapping);
        }
        self.stop.send_replace(stop.id);
        Ok(())
    }
}

impl Running {
    fn save(&self) -> io::Result<()> {
        let mut text = serde_json::to_vec(&Job {
            changed: self.progress.changed.load(Ordering::Relaxed),
            failed: self.progress.failed.load(Ordering::Relaxed),
            ..self.job.clone()
        })?;
        if text.len() > RECORD {
            return Err(io::ErrorKind::InvalidData.into());
        }
        text.resize(RECORD, b' ');
        self.file.write_all_at(&text, 0)
    }

    fn step(&mut self, step: JobStep) {
        self.job.step = step;
        // Without it the panel shows an older step.
        let _ = self.save();
    }

    /// Whether someone asked it to stop.
    pub fn stopped(&self) -> bool {
        *self.stop.borrow() == self.job.id
    }

    fn end(&mut self, result: JobResult, native: Option<NativeText>) {
        self.job.result = Some(result);
        self.job.native = native;
        self.job.ended_at = Some(unix_now());
        if self.save().is_err() {
            // The result matters more than a text for which the record has no room.
            self.job.native = None;
            let _ = self.save();
        }
    }

    /// Wait until someone asks it to stop.
    pub(super) async fn stop(&self) {
        let mut stop = self.stop.clone();
        if stop.wait_for(|id| *id == self.job.id).await.is_err() {
            // The helper ends, but the work goes on.
            std::future::pending().await
        }
    }
}

impl AsFd for Running {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}

/// Stop the job with this ID, which works on `dataset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopJob {
    pub id: u64,
    pub dataset: zino_core::change::Target,
}

impl DatasetOperation for StopJob {
    fn needs(&self) -> Option<Needs<'_>> {
        Some(Needs {
            datasets: vec![&self.dataset.name],
            pool: None,
        })
    }

    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let jobs = cx.caller.jobs.ok_or(Reason::Stale);
        let stopped = jobs.and_then(|jobs| jobs.stop(self));
        Response::of(stopped.map(|()| Payload::None))
    }
}

async fn inspect(root: &impl Root, work: &FileWork, grant: &Grant) -> Result<PlannedFiles, Reason> {
    let name = &work.dataset.name;
    match FileWork::inspect(|query| root.read(query), name, &work.action, &grant.name).await {
        Ok(planned) if planned.work == *work => match &work.action {
            FileAction::Permissions(top) if root.permissions(mounted(&planned)).await? != **top => {
                Err(Reason::Stale)
            }
            _ => Ok(planned),
        },
        Ok(_) | Err(FilesBlocked::Missing) => Err(Reason::Stale),
        Err(FilesBlocked::State(_) | FilesBlocked::Unmounted) => Err(Reason::NotAllowed),
        Err(FilesBlocked::Read(..)) => Err(Reason::StatusFailed),
    }
}

/// Checked like any write; the answer is a started job.
impl DatasetOperation for FileWork {
    fn needs(&self) -> Option<Needs<'_>> {
        let values = match &self.action {
            FileAction::Rewrite | FileAction::Permissions(_) => Vec::new(),
            FileAction::Recordsize(size) => vec![(Setting::Recordsize, size.as_str())],
        };
        // The names of the copy and the original extend the last component only.
        self.well_formed().then(|| Needs {
            datasets: vec![&self.dataset.name],
            pool: Some(PoolNeeds {
                values,
                features: Vec::new(),
            }),
        })
    }

    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        let started = async {
            let jobs = cx.caller.jobs.ok_or(Reason::NotAllowed)?;
            inspect(cx.root, self, cx.grant).await?;
            if !cx.connected() {
                return Err(Reason::NotAllowed);
            }
            jobs.begin(self.clone(), cx.grant.clone(), &cx.caller)
        };
        Response::of(started.await.map(|job| Payload::Job(Some(job))))
    }
}

/// Why a job did not reach its end.
enum Halt {
    Stopped,
    Failed(FilesFailed),
}

/// Why work on files failed, and what its command said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilesFailed {
    pub reason: Reason,
    pub native: Option<NativeText>,
}

impl From<Reason> for FilesFailed {
    fn from(reason: Reason) -> Self {
        Self {
            reason,
            native: None,
        }
    }
}

impl<T: Into<FilesFailed>> From<T> for Halt {
    fn from(failed: T) -> Self {
        Self::Failed(failed.into())
    }
}

/// Do the work of a started job and return the log entry.
pub(super) async fn work(root: &impl Root, lock: &WriteLock, mut running: Running) -> Entry {
    let done = match running.job.work.action {
        FileAction::Rewrite => rewrite(root, &mut running).await,
        FileAction::Recordsize(_) => copy(root, lock, &mut running).await,
        FileAction::Permissions(_) => set_permissions(root, &mut running).await,
    };
    let (result, code, native) = match done {
        Ok(()) => (JobResult::Done, "done".into(), None),
        Err(Halt::Stopped) => (JobResult::Stopped, "stopped".into(), None),
        Err(Halt::Failed(FilesFailed { reason, native })) => {
            (JobResult::Failed(reason), reason.code(), native)
        }
    };
    let error = native.as_ref().map(NativeText::text);
    running.end(result, native);
    let name = &running.job.work.dataset.name;
    let person = running.job.person.as_deref().map(printable);
    let person = person.map_or(String::new(), |name| format!(" person={name}"));
    Entry::of_job(
        name,
        running.job.person.clone(),
        code.clone(),
        error,
        format!("job dataset={name} result={code}{person}"),
    )
}

/// What a long command does to the files of a mounted dataset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileCommand {
    Rewrite {
        /// See [`FileWork::physical`].
        physical: bool,
    },
    /// See [`FileAction::Permissions`].
    Permissions(Box<Permissions>),
    /// Copy them to the dataset mounted at the second place.
    Copy(Mounted),
    /// Fail with [`Reason::CopyDiffers`] unless both hold the same.
    Compare(Mounted),
}

/// A dataset and where it is mounted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mounted {
    pub dataset: String,
    pub at: String,
}

async fn on_files(
    root: &impl Root,
    running: &Running,
    source: &Mounted,
    command: FileCommand,
) -> Result<(), Halt> {
    if running.stopped() {
        return Err(Halt::Stopped);
    }
    match root.on_files(command, source, running).await {
        _ if running.stopped() => Err(Halt::Stopped),
        result => result.map_err(Halt::Failed),
    }
}

fn mounted(planned: &PlannedFiles) -> Mounted {
    Mounted {
        dataset: planned.work.dataset.name.clone(),
        at: planned.mountpoint().into(),
    }
}

async fn rewrite(root: &impl Root, running: &mut Running) -> Result<(), Halt> {
    let planned = inspect(root, &running.job.work, &running.grant).await?;
    running.step(JobStep::Rewriting);
    let physical = planned.work.physical;
    let command = FileCommand::Rewrite { physical };
    on_files(root, running, &mounted(&planned), command).await
}

async fn set_permissions(root: &impl Root, running: &mut Running) -> Result<(), Halt> {
    let planned = inspect(root, &running.job.work, &running.grant).await?;
    let FileAction::Permissions(top) = &planned.work.action else {
        return Err(Reason::BadRequest.into());
    };
    running.step(JobStep::ChangingPermissions);
    let command = FileCommand::Permissions(top.clone());
    let place = mounted(&planned);
    on_files(root, running, &place, command).await?;
    // Files that were done before keep access that ended meanwhile.
    match root.permissions(place).await {
        Ok(now) if now == **top => Ok(()),
        _ => Err(Reason::Unverified.into()),
    }
}

/// The write lock, once no other change holds it.
async fn writing(lock: &WriteLock, running: &Running) -> Result<Writing, Halt> {
    loop {
        if running.stopped() {
            return Err(Halt::Stopped);
        }
        match lock.acquire() {
            Ok(writing) => return Ok(writing),
            Err(Reason::Busy) => tokio::time::sleep(RETRY).await,
            Err(reason) => return Err(reason.into()),
        }
    }
}

/// `zfs` with a fixed command line, reporting `reason` on failure.
async fn zfs<const N: usize>(
    root: &impl Root,
    writing: &Writing,
    command: [&str; N],
    reason: Reason,
) -> Result<(), FilesFailed> {
    let args = command.map(str::to_owned).to_vec();
    zfs_args(root, writing, args, reason).await
}

async fn zfs_args(
    root: &impl Root,
    writing: &Writing,
    args: Vec<String>,
    reason: Reason,
) -> Result<(), FilesFailed> {
    let wrote = root.zfs(args, Secret::Nothing, writing).await;
    wrote.map_err(|native| FilesFailed { reason, native })
}

/// Copy the files of the read-only original, compare both and swap the names. The original is
/// never written to; a remount without `readonly` as a property is gone after a reboot.
async fn copy(root: &impl Root, lock: &WriteLock, running: &mut Running) -> Result<(), Halt> {
    let planned = {
        let writing = writing(lock, running).await?;
        recheck(root, &running.grant).await?;
        let planned = inspect(root, &running.job.work, &running.grant).await?;
        let name = planned.work.dataset.name.as_str();
        // This fails while a program has a file open for writing.
        zfs(
            root,
            &writing,
            ["mount", "-o", "remount,ro", "--", name],
            Reason::InUse,
        )
        .await?;
        planned
    };
    let source = mounted(&planned);
    let mut created = None;
    let result = async {
        let (target, new) = create(root, lock, running, &planned, &mut created).await?;
        let original = Frozen::read(root, &source.dataset, &planned.source).await?;
        running.step(JobStep::Copying);
        on_files(root, running, &source, FileCommand::Copy(target.clone())).await?;
        {
            let writing = writing(lock, running).await?;
            recheck(root, &running.grant).await?;
            let current = properties(root, &target.dataset).await?;
            if current.guid != new.guid || !new.same_settings(&current) {
                return Err(Reason::Stale.into());
            }
            zfs(
                root,
                &writing,
                ["mount", "-o", "remount,ro", "--", &target.dataset],
                Reason::CopyFailed,
            )
            .await?;
        }
        let copy = Frozen::read(root, &target.dataset, &new).await?;
        running.step(JobStep::Comparing);
        on_files(root, running, &source, FileCommand::Compare(target.clone())).await?;
        let writing = release(root, lock, running, &original, &copy).await?;
        // Stop and the transition to swapping run in the same helper loop, without an await.
        if running.stopped() {
            return Err(Halt::Stopped);
        }
        running.job.step = JobStep::Swapping;
        running.save().map_err(|_| Reason::LockFailed)?;
        swap(root, &writing, &planned, new.guid).await?;
        Ok(writing)
    }
    .await;
    match result {
        Ok(writing) => Ok(share(root, &writing, &planned).await?),
        Err(halt) => {
            if !matches!(&halt, Halt::Failed(failed) if failed.reason == Reason::PartlySwapped) {
                restore(root, lock, &running.grant, &planned, created).await?;
            }
            Err(halt)
        }
    }
}

/// Create the copy and mount it where only root can reach it.
async fn create(
    root: &impl Root,
    lock: &WriteLock,
    running: &Running,
    planned: &PlannedFiles,
    created: &mut Option<u64>,
) -> Result<(Mounted, AllProperties), Halt> {
    let name = planned.work.copy();
    let at = root.private_directory(running.job.id)?;
    let writing = writing(lock, running).await?;
    recheck(root, &running.grant).await?;
    zfs_args(root, &writing, planned.create(&at), Reason::CommandFailed).await?;
    let mut new = properties(root, &name).await?;
    let FileAction::Recordsize(size) = &planned.work.action else {
        return Err(Reason::BadRequest.into());
    };
    if new.value("canmount") != Some("noauto")
        || new.value("mounted") != Some("no")
        || new.value("mountpoint") != Some(&at)
        || new.value("recordsize") != Some(size)
    {
        return Err(Reason::Stale.into());
    }
    *created = Some(new.guid);
    if let Some(quotas) = planned.default_quotas() {
        zfs_args(root, &writing, quotas, Reason::CommandFailed).await?;
        let updated = properties(root, &name).await?;
        if updated.guid != new.guid {
            return Err(Reason::Stale.into());
        }
        new = updated;
    }
    zfs(
        root,
        &writing,
        ["mount", "--", &name],
        Reason::CommandFailed,
    )
    .await?;
    Ok((Mounted { dataset: name, at }, new))
}

async fn properties(root: &impl Root, name: &str) -> Result<AllProperties, Reason> {
    let now = root.read(Query::AllProperties(name.into())).await;
    dataset::all_properties(now.capture(), name).map_err(|_| Reason::StatusFailed)
}

/// A read-only mount still permits rollbacks and property changes.
struct Frozen<'a> {
    name: &'a str,
    before: &'a AllProperties,
    contents: Contents,
}

impl<'a> Frozen<'a> {
    async fn read(
        root: &impl Root,
        name: &'a str,
        before: &'a AllProperties,
    ) -> Result<Self, Reason> {
        let contents = Contents::read(|query| root.read(query), name)
            .await
            .map_err(|_| Reason::StatusFailed)?;
        Ok(Self {
            name,
            before,
            contents,
        })
    }

    async fn check(&self, root: &impl Root) -> Result<(), Reason> {
        let now = properties(root, self.name).await?;
        if now.guid != self.before.guid
            || now.value("mounted") != Some("yes")
            || now.value("readonly") != Some("on")
            || !self.before.same_settings(&now)
            || !self
                .contents
                .unchanged(|query| root.read(query), self.name)
                .await
                .map_err(|_| Reason::StatusFailed)?
        {
            return Err(Reason::Stale);
        }
        Ok(())
    }
}

/// Unmount the original once no program uses it. Return the lock the swap goes on with.
async fn release(
    root: &impl Root,
    lock: &WriteLock,
    running: &mut Running,
    original: &Frozen<'_>,
    copy: &Frozen<'_>,
) -> Result<Writing, Halt> {
    let name = original.name;
    loop {
        let writing = writing(lock, running).await?;
        recheck(root, &running.grant).await?;
        copy.check(root).await?;
        original.check(root).await?;
        if running.stopped() {
            return Err(Halt::Stopped);
        }
        if root
            .zfs(
                vec!["unmount".into(), "--".into(), name.into()],
                Secret::Nothing,
                &writing,
            )
            .await
            .is_ok()
        {
            return Ok(writing);
        }
        drop(writing);
        if running.job.step != JobStep::Waiting {
            running.step(JobStep::Waiting);
        }
        tokio::time::sleep(RETRY).await;
    }
}

async fn swap(
    root: &impl Root,
    writing: &Writing,
    planned: &PlannedFiles,
    new: u64,
) -> Result<(), Halt> {
    let name = planned.work.dataset.name.as_str();
    let (copy, original) = (planned.work.copy(), planned.work.original());
    // A rename also moves any children created while the job was running.
    let listed = dataset::list(root.read(Query::DatasetList).await.capture())
        .map_err(|_| Reason::StatusFailed)?;
    let changed = |name: &str, id| {
        listed.get(name).is_none_or(|d| d.guid != id)
            || listed
                .keys()
                .any(|other| other != name && in_subtree(other, name))
    };
    if changed(name, planned.source.guid) || changed(&copy, new) || listed.contains_key(&original) {
        return Err(Reason::Stale.into());
    }
    zfs(
        root,
        writing,
        ["unmount", "--", &copy],
        Reason::CommandFailed,
    )
    .await?;
    // Both would otherwise be mounted at the same place after a reboot.
    zfs(
        root,
        writing,
        ["set", "--", "canmount=noauto", name],
        Reason::CommandFailed,
    )
    .await?;
    zfs(
        root,
        writing,
        ["rename", "--", name, &original],
        Reason::CommandFailed,
    )
    .await?;
    let renamed = zfs(
        root,
        writing,
        ["rename", "--", &copy, name],
        Reason::CommandFailed,
    )
    .await;
    if let Err(failed) = renamed {
        zfs(
            root,
            writing,
            ["rename", "--", &original, name],
            Reason::PartlySwapped,
        )
        .await?;
        return Err(failed.into());
    }
    for args in planned.settle() {
        zfs_args(root, writing, args, Reason::PartlySwapped).await?;
    }
    zfs(root, writing, ["mount", "--", name], Reason::PartlySwapped).await?;
    let swapped = (guid(root, name).await, guid(root, &original).await);
    match swapped == (Ok(new), Ok(planned.source.guid)) {
        true => Ok(()),
        false => Err(Reason::PartlySwapped.into()),
    }
}

/// Share the mounted dataset again.
async fn share(
    root: &impl Root,
    writing: &Writing,
    planned: &PlannedFiles,
) -> Result<(), FilesFailed> {
    let name = planned.work.dataset.name.as_str();
    match planned.shared() {
        true => zfs(root, writing, ["share", "--", name], Reason::NotShared).await,
        false => Ok(()),
    }
}

async fn guid(root: &impl Root, name: &str) -> Result<u64, Reason> {
    dataset::find(|query| root.read(query), name)
        .await
        .map_err(|_| Reason::StatusFailed)?
        .map(|dataset| dataset.guid)
        .ok_or(Reason::Stale)
}

/// Make the original writable again. An unfinished copy stays, unmounted, for the operator.
async fn restore(
    root: &impl Root,
    lock: &WriteLock,
    grant: &Grant,
    planned: &PlannedFiles,
    created: Option<u64>,
) -> Result<(), FilesFailed> {
    let name = planned.work.dataset.name.as_str();
    let writing = loop {
        match lock.acquire() {
            Err(Reason::Busy) => tokio::time::sleep(RETRY).await,
            other => break other.map_err(|_| Reason::NotRestored)?,
        }
    };
    recheck(root, grant)
        .await
        .map_err(|_| Reason::NotRestored)?;
    let cleanup = match created {
        None => Ok(()),
        Some(id) => unmount_copy(root, &writing, &planned.work.copy(), id).await,
    };
    let original = dataset::find(|query| root.read(query), name)
        .await
        .map_err(|_| Reason::NotRestored)?
        .filter(|dataset| dataset.guid == planned.source.guid)
        .ok_or(Reason::NotRestored)?;
    if original.mounted_at().is_some() {
        zfs(
            root,
            &writing,
            ["mount", "-o", "remount,rw", "--", name],
            Reason::NotRestored,
        )
        .await?;
    } else {
        // The swap had already unmounted it.
        zfs_args(root, &writing, planned.canmount(), Reason::NotRestored).await?;
        zfs(root, &writing, ["mount", "--", name], Reason::NotRestored).await?;
        share(root, &writing, planned).await?;
    }
    cleanup
}

async fn unmount_copy(
    root: &impl Root,
    writing: &Writing,
    name: &str,
    id: u64,
) -> Result<(), FilesFailed> {
    let found = dataset::find(|query| root.read(query), name)
        .await
        .map_err(|_| Reason::NotRestored)?;
    if let Some(dataset) = found
        && dataset.guid == id
        && dataset.mounted_at().is_some()
    {
        zfs(root, writing, ["unmount", "--", name], Reason::NotRestored).await?;
    }
    Ok(())
}

/// A directory only `owner` can enter, where the copy is mounted until the swap. Tests use their
/// own account instead of root.
pub(super) fn private_directory(parent: &Path, owner: u32, id: u64) -> Result<String, Reason> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let created = std::fs::DirBuilder::new().mode(0o700).create(parent);
    let found = std::fs::symlink_metadata(parent).map_err(|_| Reason::CommandFailed)?;
    let exists = created.is_err_and(|e| e.kind() != io::ErrorKind::AlreadyExists);
    if exists || !found.is_dir() || found.uid() != owner || found.mode() & 0o077 != 0 {
        return Err(Reason::CommandFailed);
    }
    Ok(format!("{}/{id}", parent.display()))
}

/// Start the native command in the directory of the mounted source, which it cannot leave
/// through a symlink that someone put into the path meanwhile.
pub(super) async fn run(
    command: FileCommand,
    source: &Mounted,
    job: &Running,
) -> Result<(), FilesFailed> {
    if let FileCommand::Permissions(top) = command {
        return Ok(change_permissions(*top, source, job).await?);
    }
    let dir = files::mounted(source)?;
    let target;
    let (program, args) = match &command {
        FileCommand::Permissions(_) => return Err(Reason::BadRequest.into()),
        FileCommand::Rewrite { physical } => (query::ZFS, rewrite_args(*physical, ".")),
        FileCommand::Copy(copy) | FileCommand::Compare(copy) => {
            files::mounted(copy)?;
            target = format!("{}/", copy.at);
            let compare = matches!(command, FileCommand::Compare(_));
            (query::RSYNC, rsync_args(compare, "./", &target))
        }
    };
    let listen = matches!(command, FileCommand::Compare(_));
    let native = Native {
        program: Path::new(program),
        args: args.into_iter().map(str::to_owned).collect(),
        // None of them does.
        secret: Secret::Nothing,
        runtime: Path::new(SOCKET_DIR),
        lock: job.as_fd(),
    };
    let ended = host::on_files(native, &dir, listen, job.stop())
        .await
        .map_err(|_| Reason::CommandFailed)?;
    outcome(&command, &ended).map_err(|reason| FilesFailed {
        reason,
        // One that differs was only not read to its end.
        native: ended.errors.filter(|_| !ended.output),
    })
}

/// Walk through the files in a thread and record how far it is.
async fn change_permissions(
    top: Permissions,
    source: &Mounted,
    job: &Running,
) -> Result<(), Reason> {
    let progress = EndsWith(job.progress.clone());
    let (place, counts) = (source.clone(), job.progress.clone());
    let mut walk =
        tokio::task::spawn_blocking(move || permissions::set_below(&place, &top, &counts));
    let mut look = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            done = &mut walk => break done.map_err(|_| Reason::Unverified)?,
            () = job.stop(), if !job.stopped() => {}
            _ = look.tick() => {
                // Without it the panel shows an older count.
                let _ = job.save();
            }
        }
        if job.stopped() {
            progress.0.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn outcome(command: &FileCommand, ended: &Ended) -> Result<(), Reason> {
    match (command, ended.code) {
        _ if ended.output => Err(Reason::CopyDiffers),
        (_, Some(0)) => Ok(()),
        (FileCommand::Rewrite { .. }, Some(libc::ENOSPC)) => Err(Reason::NoSpace),
        (FileCommand::Rewrite { .. }, _) => Err(Reason::CommandFailed),
        _ => Err(Reason::CopyFailed),
    }
}

#[cfg(test)]
mod tests;
