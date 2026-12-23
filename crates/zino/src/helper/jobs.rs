//! Work on files that outlives its request (ADR 0043).
//!
//! One file beside the socket is both the lock and the record. The running native command
//! inherits the lock, so a new helper still sees the job of an earlier one.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use super::datasets::{Context, DatasetOperation, Needs, PoolNeeds};
use super::grants::recheck;
use super::socket::code;
use super::{Grant, Grants, Payload, Reason, Response, Root, WriteLock, Writing, files};
use crate::change::{
    FileAction, FileWork, FilesBlocked, Job, JobResult, JobStep, PlannedFiles, Setting, in_subtree,
};
use crate::dataset;
use crate::host::{self, Query};
use crate::metrics::unix_now;

/// A record always has this size, so that a shorter one leaves nothing of a longer one behind.
const RECORD: usize = 2048;
/// How often a job looks again for something it waits for.
const RETRY: Duration = Duration::from_secs(2);

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    job: Job,
    /// The native command at work, if there is one.
    pid: Option<u32>,
}

/// The one job of this host.
pub struct Jobs {
    path: PathBuf,
    queue: mpsc::UnboundedSender<Running>,
    /// The ID of the job that should stop.
    stop: Arc<AtomicU64>,
}

/// A started job. It holds the lock until it is dropped and its last command has ended.
pub struct Running {
    file: File,
    job: Job,
    grant: Grant,
    stop: Arc<AtomicU64>,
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

fn record(file: &File) -> Option<Record> {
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
            stop: Arc::default(),
        };
        (jobs, started)
    }

    /// The running or the last job.
    fn last(&self) -> Option<Record> {
        let file = File::open(&self.path).ok()?;
        let held = held(&file);
        let mut last = record(&file)?;
        if last.job.result.is_some() || held {
            return Some(last);
        }
        // It may have ended between the two readings. Otherwise nobody saw its end.
        let again = record(&file)?;
        if again.job.id != last.job.id || again.job.result.is_some() {
            return Some(again);
        }
        last.job.result = Some(JobResult::Unknown);
        Some(last)
    }

    /// The last job, if it concerns a granted dataset.
    pub(super) fn status(&self, grants: &Grants) -> Option<Job> {
        let job = self.last()?.job;
        let name = &job.work.dataset.name;
        let granted = |grant: &Grant| in_subtree(name, &grant.name);
        grants.datasets().iter().any(granted).then_some(job)
    }

    fn begin(&self, work: FileWork, grant: Grant, uid: u32) -> Result<Job, Reason> {
        let file = open(&self.path).map_err(|_| Reason::LockFailed)?;
        take(&file)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let job = Job {
            id: now.map_or(0, |now| now.as_millis() as u64),
            work,
            uid,
            step: JobStep::Preparing,
            result: None,
            ended_at: None,
        };
        let running = Running {
            file,
            job: job.clone(),
            grant,
            stop: self.stop.clone(),
        };
        running.save(None).map_err(|_| Reason::LockFailed)?;
        self.queue.send(running).map_err(|_| Reason::LockFailed)?;
        Ok(job)
    }

    /// Ask the job to stop, also one that an earlier helper started.
    fn stop(&self, stop: &StopJob) -> Result<(), Reason> {
        let current = |last: &Record| {
            last.job.id == stop.id && last.job.work.dataset == stop.dataset && !ended(&last.job)
        };
        let last = self.last().filter(current).ok_or(Reason::Stale)?;
        self.stop.store(stop.id, Ordering::SeqCst);
        let Some(pid) = last.pid else { return Ok(()) };
        // SAFETY: pidfd_open takes no pointers and returns a new descriptor owned by the caller.
        let process = unsafe {
            match libc::syscall(libc::SYS_pidfd_open, pid, 0) {
                -1 => return Ok(()),
                fd => OwnedFd::from_raw_fd(fd as i32),
            }
        };
        // The process could have ended before. Only if the job still names it, it is ours.
        if self
            .last()
            .is_some_and(|now| current(&now) && now.pid == last.pid)
        {
            // SAFETY: a null siginfo makes this a plain signal to the process of a live descriptor.
            unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    process.as_raw_fd(),
                    libc::SIGTERM,
                    std::ptr::null::<libc::siginfo_t>(),
                    0,
                );
            }
        }
        Ok(())
    }
}

fn ended(job: &Job) -> bool {
    job.result.is_some()
}

impl Running {
    fn save(&self, pid: Option<u32>) -> io::Result<()> {
        let record = Record {
            job: self.job.clone(),
            pid,
        };
        let mut text = serde_json::to_vec(&record)?;
        if text.len() > RECORD {
            return Err(io::ErrorKind::InvalidData.into());
        }
        text.resize(RECORD, b' ');
        self.file.write_all_at(&text, 0)
    }

    fn step(&mut self, step: JobStep) {
        self.job.step = step;
        // Without it the panel shows an older step.
        let _ = self.save(None);
    }

    /// Whether someone asked it to stop.
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst) == self.job.id
    }

    fn end(&mut self, result: JobResult) {
        self.job.result = Some(result);
        self.job.ended_at = Some(unix_now());
        let _ = self.save(None);
    }

    /// Note the process a stop has to reach. A stop that came just before is repeated here.
    pub(super) fn started(&self, pid: u32) {
        let _ = self.save(Some(pid));
        if self.stopped() {
            // SAFETY: the caller has not waited for its child yet, so the ID is still its own.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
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
    pub dataset: crate::change::Target,
}

impl DatasetOperation for StopJob {
    fn needs(&self) -> Option<Needs<'_>> {
        Some(Needs {
            datasets: vec![&self.dataset.name],
            pool: None,
        })
    }

    async fn run<R: Root>(&self, cx: &Context<'_, R>) -> Response {
        match cx
            .caller
            .jobs
            .ok_or(Reason::Stale)
            .and_then(|jobs| jobs.stop(self))
        {
            Ok(()) => Response::done(Payload::None),
            Err(reason) => Response::refused(reason),
        }
    }
}

async fn inspect(root: &impl Root, work: &FileWork, grant: &Grant) -> Result<PlannedFiles, Reason> {
    let name = &work.dataset.name;
    match FileWork::inspect(|query| root.read(query), name, &work.action, &grant.name).await {
        Ok(planned) if planned.work == *work => Ok(planned),
        Ok(_) | Err(FilesBlocked::Missing) => Err(Reason::Stale),
        Err(FilesBlocked::State(_)) => Err(Reason::NotAllowed),
        Err(FilesBlocked::Read(..)) => Err(Reason::StatusFailed),
    }
}

/// Checked like any write; the answer is a started job.
impl DatasetOperation for FileWork {
    fn needs(&self) -> Option<Needs<'_>> {
        let values = match &self.action {
            FileAction::Rewrite => Vec::new(),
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
            jobs.begin(self.clone(), cx.grant.clone(), cx.caller.peer.uid)
        };
        match started.await {
            Ok(job) => Response::done(Payload::Job(Some(job))),
            Err(reason) => Response::refused(reason),
        }
    }
}

/// Why a job did not reach its end.
enum Halt {
    Stopped,
    Failed(Reason),
}

impl From<Reason> for Halt {
    fn from(reason: Reason) -> Self {
        Self::Failed(reason)
    }
}

/// Do the work of a started job and return the log entry.
pub(super) async fn work(root: &impl Root, lock: &WriteLock, mut running: Running) -> String {
    let done = match running.job.work.action {
        FileAction::Rewrite => rewrite(root, &mut running).await,
        FileAction::Recordsize(_) => copy(root, lock, &mut running).await,
    };
    let (result, code) = match done {
        Ok(()) => (JobResult::Done, "done".into()),
        Err(Halt::Stopped) => (JobResult::Stopped, "stopped".into()),
        Err(Halt::Failed(reason)) => (JobResult::Failed(reason), code(reason)),
    };
    running.end(result);
    let name = &running.job.work.dataset.name;
    format!("job dataset={name} result={code}")
}

/// What a long command does to the files of a mounted dataset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileCommand {
    Rewrite,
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
    on_files(root, running, &mounted(&planned), FileCommand::Rewrite).await
}

/// The write lock, once no other change holds it.
async fn writing(lock: &WriteLock, running: &Running) -> Result<Writing, Halt> {
    loop {
        match lock.acquire() {
            Ok(writing) => return Ok(writing),
            Err(Reason::Busy) if running.stopped() => return Err(Halt::Stopped),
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
) -> Result<(), Reason> {
    let args = command.map(str::to_owned).to_vec();
    zfs_args(root, writing, args, reason).await
}

async fn zfs_args(
    root: &impl Root,
    writing: &Writing,
    args: Vec<String>,
    reason: Reason,
) -> Result<(), Reason> {
    match root.zfs(args, None, writing).await {
        true => Ok(()),
        false => Err(reason),
    }
}

/// Copy the files of the read-only original, compare both and swap the names. The original is
/// never written to; a remount without `readonly` as a property is gone after a reboot.
async fn copy(root: &impl Root, lock: &WriteLock, running: &mut Running) -> Result<(), Halt> {
    let planned = inspect(root, &running.job.work, &running.grant).await?;
    let source = mounted(&planned);
    let name = source.dataset.as_str();
    {
        let writing = writing(lock, running).await?;
        // This fails while a program has a file open for writing.
        zfs(
            root,
            &writing,
            ["mount", "-o", "remount,ro", "--", name],
            Reason::InUse,
        )
        .await?;
    }
    let copied = async {
        let target = create(root, lock, running, &planned).await?;
        running.step(JobStep::Copying);
        on_files(root, running, &source, FileCommand::Copy(target.clone())).await?;
        running.step(JobStep::Comparing);
        on_files(root, running, &source, FileCommand::Compare(target)).await?;
        release(root, lock, running, &planned).await
    };
    let result = match copied.await {
        Ok(writing) => {
            running.step(JobStep::Swapping);
            swap(root, &writing, running, &planned).await
        }
        Err(halt) => Err(halt),
    };
    match result {
        Err(halt) if !matches!(halt, Halt::Failed(Reason::PartlySwapped)) => {
            restore(root, lock, &planned).await?;
            Err(halt)
        }
        result => result,
    }
}

/// Create the copy and mount it where only root can reach it.
async fn create(
    root: &impl Root,
    lock: &WriteLock,
    running: &Running,
    planned: &PlannedFiles,
) -> Result<Mounted, Halt> {
    let name = planned.work.copy();
    let at = root.private_directory(running.job.id)?;
    let writing = writing(lock, running).await?;
    zfs_args(root, &writing, planned.create(&at), Reason::CommandFailed).await?;
    if let Some(quotas) = planned.default_quotas() {
        zfs_args(root, &writing, quotas, Reason::CommandFailed).await?;
    }
    zfs(
        root,
        &writing,
        ["mount", "--", &name],
        Reason::CommandFailed,
    )
    .await?;
    Ok(Mounted { dataset: name, at })
}

/// Unmount the original once no program uses it. Return the lock the swap goes on with.
async fn release(
    root: &impl Root,
    lock: &WriteLock,
    running: &mut Running,
    planned: &PlannedFiles,
) -> Result<Writing, Halt> {
    let name = planned.work.dataset.name.as_str();
    loop {
        if running.stopped() {
            return Err(Halt::Stopped);
        }
        let writing = writing(lock, running).await?;
        let now = root.read(Query::AllProperties(name.into())).await;
        let now = dataset::all_properties(now.capture(), name).map_err(|_| Reason::StatusFailed)?;
        // Writable again means that the copy may be out of date.
        if now.guid != planned.source.guid || now.value("readonly") != Some("on") {
            return Err(Reason::Stale.into());
        }
        if root
            .zfs(
                vec!["unmount".into(), "--".into(), name.into()],
                None,
                &writing,
            )
            .await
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
    running: &Running,
    planned: &PlannedFiles,
) -> Result<(), Halt> {
    let name = planned.work.dataset.name.as_str();
    let (copy, original) = (planned.work.copy(), planned.work.original());
    recheck(root, &running.grant).await?;
    let new = guid(root, &copy).await?;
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
    if !root
        .zfs(
            vec!["rename".into(), "--".into(), copy, name.into()],
            None,
            writing,
        )
        .await
    {
        zfs(
            root,
            writing,
            ["rename", "--", &original, name],
            Reason::PartlySwapped,
        )
        .await?;
        return Err(Reason::CommandFailed.into());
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

async fn guid(root: &impl Root, name: &str) -> Result<u64, Reason> {
    dataset::list(root.read(Query::DatasetList).await.capture())
        .map_err(|_| Reason::StatusFailed)?
        .get(name)
        .map(|dataset| dataset.guid)
        .ok_or(Reason::Stale)
}

/// Make the original writable again. An unfinished copy stays, unmounted, for the operator.
async fn restore(root: &impl Root, lock: &WriteLock, planned: &PlannedFiles) -> Result<(), Reason> {
    let name = planned.work.dataset.name.as_str();
    let writing = loop {
        match lock.acquire() {
            Err(Reason::Busy) => tokio::time::sleep(RETRY).await,
            other => break other.map_err(|_| Reason::NotRestored)?,
        }
    };
    // It may not exist or not be mounted.
    let copy = planned.work.copy();
    let _ = zfs(
        root,
        &writing,
        ["unmount", "--", &copy],
        Reason::CommandFailed,
    )
    .await;
    if zfs(
        root,
        &writing,
        ["mount", "-o", "remount,rw", "--", name],
        Reason::InUse,
    )
    .await
    .is_ok()
    {
        return Ok(());
    }
    // The swap had already unmounted it.
    zfs_args(root, &writing, planned.canmount(), Reason::NotRestored).await?;
    zfs(root, &writing, ["mount", "--", name], Reason::NotRestored).await
}

/// A directory only root can enter, where the copy is mounted until the swap.
pub(super) fn private_directory(parent: &Path, id: u64) -> Result<String, Reason> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let created = std::fs::DirBuilder::new().mode(0o700).create(parent);
    let found = std::fs::symlink_metadata(parent).map_err(|_| Reason::CommandFailed)?;
    let exists = created.is_err_and(|e| e.kind() != io::ErrorKind::AlreadyExists);
    if exists || !found.is_dir() || found.uid() != 0 || found.mode() & 0o077 != 0 {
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
) -> Result<(), Reason> {
    let dir = files::mounted(source)?;
    let target;
    let (program, args) = match &command {
        FileCommand::Rewrite => (host::ZFS, vec!["rewrite", "-r", "-x", "."]),
        FileCommand::Copy(copy) | FileCommand::Compare(copy) => {
            files::mounted(copy)?;
            target = format!("{}/", copy.at);
            // Archive with hard links, ACLs, extended attributes and holes, and without the
            // snapshots that `snapdir=visible` shows.
            let mut args = vec!["-aHAXSx", "--numeric-ids", "--delete", "--exclude=/.zfs"];
            if let FileCommand::Compare(_) = command {
                args.extend(["--dry-run", "--checksum", "--itemize-changes"]);
            }
            args.extend(["./", &target]);
            (host::RSYNC, args)
        }
    };
    let listen = matches!(command, FileCommand::Compare(_));
    let started = |pid| job.started(pid);
    let ended = host::on_files(
        Path::new(program),
        &args,
        &dir,
        job.as_fd(),
        listen,
        started,
    )
    .await
    .map_err(|_| Reason::CommandFailed)?;
    match (command, ended.code) {
        _ if ended.output => Err(Reason::CopyDiffers),
        (_, Some(0)) => Ok(()),
        (FileCommand::Rewrite, Some(libc::ENOSPC)) => Err(Reason::NoSpace),
        (FileCommand::Rewrite, _) => Err(Reason::CommandFailed),
        _ => Err(Reason::CopyFailed),
    }
}
