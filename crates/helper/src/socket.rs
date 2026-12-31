//! The restricted Unix socket: binding, peer checks, logging and the client.

use std::fs::{self, DirBuilder, Permissions};
use std::future::Future;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, chown};
use std::os::unix::net;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::io::Errno;
use rustix::net::RecvFlags;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Mutex;

use zino_core::secret::Wiped;

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;

use super::datasets::Caller;
use super::{
    DatasetOp, Grants, Incoming, Jobs, Operation, ParameterOp, Peer, Reason, Reply, Response, Root,
    ScheduleOp, SettingsOp, ShareOp, WriteLock, files, jobs, protocol::MAX_REQUEST, refusal,
    settings, sign_in,
};
use zino_core::change::{FileAction, PropertyAction};
use zino_core::dataset::valid_name;
use zino_core::maintenance::{Op, valid_pool_name};
use zino_core::schedule::policy::valid_dataset;
use zino_core::schedule::selftest::{Whose, valid_disk_name};
use zino_core::schedule::timer::Wanted;

pub const SOCKET_DIR: &str = "/run/zino";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// An answer lists the datasets of its request again.
pub(super) const MAX_REPLY: u64 = MAX_REQUEST as u64;
/// Longer than a few bounded native readings.
pub(super) const CLIENT_TIMEOUT: Duration = Duration::from_secs(40);
/// How long `serve` waits for a write before calling its outcome unknown (ADR 0030).
pub(super) const WRITE_TIMEOUT: Duration = Duration::from_secs(120);
/// How long running answers may take after the stop. systemd kills a service after 90 seconds.
const LAST_ANSWERS: Duration = Duration::from_secs(60);

/// The socket that serves `uid`.
pub fn socket_path(uid: u32) -> PathBuf {
    Path::new(SOCKET_DIR).join(format!("{uid}.sock"))
}

/// Why the helper cannot serve.
#[derive(Debug)]
pub enum StartError {
    /// The socket directory is not a real directory owned by `owner`.
    UnsafeDirectory,
    /// Another helper answers on the socket.
    AlreadyRunning,
    Io(io::Error),
}

impl From<io::Error> for StartError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Where and for whom to listen. Tests use their own directory and owner.
pub struct Listen {
    pub socket: PathBuf,
    /// The account that may connect.
    pub operator: u32,
    /// Who must own the socket directory: root in production.
    pub directory_owner: u32,
    pub read_only: bool,
    /// What the helper may change.
    pub grants: Grants,
    /// Whether it verifies passwords for the operator, who is then a service.
    pub sign_in: bool,
}

/// Create the socket for the operator only; refuse an unsafe directory.
pub fn bind(listen: &Listen) -> Result<UnixListener, StartError> {
    let dir = listen.socket.parent().ok_or(StartError::UnsafeDirectory)?;
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            let writable_by_others = meta.mode() & 0o022 != 0;
            if !meta.is_dir() || meta.uid() != listen.directory_owner || writable_by_others {
                return Err(StartError::UnsafeDirectory);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            DirBuilder::new().mode(0o755).create(dir)?;
            fs::set_permissions(dir, Permissions::from_mode(0o755))?;
        }
        Err(e) => return Err(e.into()),
    }
    if fs::symlink_metadata(&listen.socket).is_ok() {
        if net::UnixStream::connect(&listen.socket).is_ok() {
            return Err(StartError::AlreadyRunning);
        }
        fs::remove_file(&listen.socket)?;
    }
    let listener = UnixListener::bind(&listen.socket)?;
    // The peer check below also covers the moment before these take effect.
    chown(&listen.socket, Some(listen.operator), None)?;
    fs::set_permissions(&listen.socket, Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// How many connections the helper answers at once; more wait to be accepted.
const MAX_CONNECTIONS: usize = 16;

/// Answer requests until `stop`, then remove the socket.
///
/// Connections are answered concurrently, but at most one native write runs at
/// a time on this host (ADR 0030). Running answers may finish after the stop, so
/// that a change is also checked and, if refused, undone. One that takes longer
/// is dropped; a native write it started keeps running and keeps the lock, and
/// its outcome is then unknown to `serve`.
pub async fn serve(
    root: &impl Root,
    listen: &Listen,
    listener: UnixListener,
    stop: impl Future<Output = ()>,
    mut log: impl FnMut(String),
) {
    let lock = WriteLock::beside(&listen.socket);
    // A dropped job leaves its native command running, like a dropped answer. After the stop it
    // still finishes the step for which it holds the write lock.
    let (jobs, mut started) = Jobs::beside(&listen.socket);
    let checking = Mutex::new(());
    let mut working = FuturesUnordered::new();
    let mut answering = FuturesUnordered::new();
    let mut stop = std::pin::pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop => break,
            Some(entry) = answering.next(), if !answering.is_empty() => {
                if let Some(line) = entry {
                    log(line);
                }
            }
            Some(job) = started.recv() => working.push(jobs::work(root, &lock, job)),
            Some(line) = working.next(), if !working.is_empty() => log(line),
            accepted = listener.accept(), if answering.len() < MAX_CONNECTIONS => {
                match accepted {
                    Ok((stream, _)) => answering.push(respond(root, listen, &lock, &checking, Some(&jobs), stream)),
                    Err(error) => {
                        log(format!("cannot accept a connection: {error}"));
                        // A lasting error, such as too many open files, must not spin.
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                }
            }
        }
    }
    drop(listener);
    let _ = fs::remove_file(&listen.socket);
    let finish = async {
        // A job holds the lock where it must not end, as between the two renames of a swap.
        let idle = || !matches!(lock.acquire(), Err(Reason::Busy));
        while !answering.is_empty() || !working.is_empty() && !idle() {
            tokio::select! {
                Some(entry) = answering.next(), if !answering.is_empty() => {
                    if let Some(line) = entry {
                        log(line);
                    }
                }
                Some(line) = working.next(), if !working.is_empty() => log(line),
                () = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        }
    };
    let _ = tokio::time::timeout(LAST_ANSWERS, finish).await;
}

fn connected(stream: &UnixStream) -> bool {
    let flags = RecvFlags::PEEK | RecvFlags::DONTWAIT;
    matches!(
        rustix::net::recv(stream, &mut [0; 1], flags),
        Err(Errno::AGAIN)
    )
}

/// Check the peer, answer one request and return the log entry.
pub async fn answer(root: &impl Root, listen: &Listen, stream: UnixStream) -> Option<String> {
    respond(
        root,
        listen,
        &WriteLock::alone(),
        &Mutex::new(()),
        None,
        stream,
    )
    .await
}

async fn respond(
    root: &impl Root,
    listen: &Listen,
    lock: &WriteLock,
    checking: &Mutex<()>,
    jobs: Option<&Jobs>,
    stream: UnixStream,
) -> Option<String> {
    let credentials = stream.peer_cred().ok();
    let peer = credentials.map(|c| Peer {
        uid: c.uid(),
        gid: c.gid(),
        groups: files::peer_groups(stream.as_raw_fd()).ok(),
    });
    let (mut read, write) = stream.into_split();
    let Some(peer) = peer.filter(|peer| peer.uid == listen.operator) else {
        let peer = credentials.map_or("unknown".into(), |c| c.uid().to_string());
        let response = refusal(listen.read_only, Reason::WrongPeer);
        return reply(
            write,
            &response,
            format!("refused peer uid={peer}"),
            MAX_REPLY,
        )
        .await;
    };
    // The request may carry a passphrase, so it lives in one buffer that is wiped on drop.
    let mut line = Wiped::with_capacity(MAX_REQUEST);
    let got = tokio::time::timeout(REQUEST_TIMEOUT, read_line(&mut read, &mut line.0)).await;
    let Ok(Ok(Some(end))) = got else {
        let response = refusal(listen.read_only, Reason::BadRequest);
        return reply(
            write,
            &response,
            "refused unreadable request".into(),
            MAX_REPLY,
        )
        .await;
    };
    // Anything after the newline means the client is not waiting quietly for one answer.
    let extra = line.0.len() > end;
    let mut person = String::new();
    let mut appeared = String::new();
    let (response, op, reply_limit) = match Incoming::decode(&line.0[..end]) {
        Ok(Incoming::SignIn(request)) => {
            drop(line);
            let reply_limit = request.reply_limit();
            let (response, op) = sign_in::check(root, listen, checking, request).await;
            let read_only = listen.read_only;
            let response = Response {
                read_only,
                ..response
            };
            (response, op, reply_limit)
        }
        Ok(Incoming::Settings(request)) => {
            drop(line);
            person = format!(" person={}", printable(&request.person));
            let op = match &request.op {
                SettingsOp::Read => READS_SETTINGS.to_owned(),
                SettingsOp::Save { change, .. } => {
                    format!("op=settings.save key={:?}", change.key())
                }
            };
            let reply_limit = request.reply_limit();
            let response = settings::answer(root, listen, request).await;
            let read_only = listen.read_only;
            let response = Response {
                read_only,
                ..response
            };
            (response, op, reply_limit)
        }
        Ok(request) => {
            drop(line);
            let op = describe(&request);
            if let Some(name) = request.person() {
                person = format!(" person={}", printable(name));
            }
            let reply_limit = request.reply_limit();
            let still_there = || !extra && connected(read.as_ref());
            let datasets = listen.grants.datasets().iter();
            let missing: Vec<_> = datasets.filter(|named| named.bound().is_none()).collect();
            let response = request
                .run(
                    root,
                    listen.read_only,
                    &listen.grants,
                    lock,
                    Caller::new(jobs, &peer, &still_there),
                )
                .await;
            for grant in missing.iter().filter_map(|named| named.bound()) {
                let name = printable(&grant.name);
                appeared += &format!(" granted={name} guid={}", grant.guid);
            }
            (response, op, reply_limit)
        }
        Err(reason) => (refusal(listen.read_only, reason), "op=?".into(), MAX_REPLY),
    };
    let result = match response.reason {
        None => "done".to_owned(),
        Some(reason) => reason.code(),
    };
    let entry = format!(
        "uid={}{person} {op}{appeared} result={result}",
        listen.operator
    );
    let entry = reply(write, &response, entry, reply_limit).await;
    // `serve` asks every few seconds while a job runs, and for the settings with each page.
    entry.filter(|_| op != ASKS_FOR_JOB && op != READS_SETTINGS)
}

/// Read up to the first newline into `line` without growing it, so no copy is left behind.
async fn read_line(read: &mut OwnedReadHalf, line: &mut Vec<u8>) -> io::Result<Option<usize>> {
    loop {
        if let Some(newline) = line.iter().position(|&b| b == b'\n') {
            return Ok(Some(newline + 1));
        }
        let room = (line.capacity() - line.len()) as u64;
        if room == 0 || (&mut *read).take(room).read_buf(line).await? == 0 {
            return Ok(None);
        }
    }
}

/// Send one answer and return the log entry, noting an answer that did not arrive.
async fn reply(
    mut write: OwnedWriteHalf,
    response: &Response,
    entry: String,
    reply_limit: u64,
) -> Option<String> {
    let mut body = serde_json::to_vec(response).ok()?;
    body.push(b'\n');
    if body.len() as u64 > reply_limit
        || !matches!(
            tokio::time::timeout(REQUEST_TIMEOUT, write.write_all(&body)).await,
            Ok(Ok(()))
        )
    {
        return Some(format!("{entry} reply=undelivered"));
    }
    Some(entry)
}

/// The name of an account for the log, where a space would look like the next field.
pub(super) fn printable(name: &str) -> String {
    name.escape_default().to_string().replace(' ', "\\x20")
}

/// A name for the log, if it is one.
fn known(name: &str) -> &str {
    if valid_name(name) { name } else { "?" }
}

const ASKS_FOR_JOB: &str = "op=dataset.job";
const READS_SETTINGS: &str = "op=settings.read";

/// A log label built only from validated names, never from raw input.
fn describe(request: &Incoming) -> String {
    match request {
        Incoming::Maintenance(r) => {
            let op = match r.op.as_str() {
                "hello" => "hello",
                name => Op::parse(name).map_or("?", Op::name),
            };
            let pool = r
                .pool
                .as_deref()
                .filter(|name| valid_pool_name(name))
                .unwrap_or("?");
            format!("op={op} pool={pool}")
        }
        Incoming::Disk(r) => {
            let pool = Some(r.pool.as_str()).filter(|name| valid_pool_name(name));
            format!("op=disk.smart pool={}", pool.unwrap_or("?"))
        }
        Incoming::SignIn(_) => "op=sign_in".into(),
        Incoming::Settings(_) => READS_SETTINGS.into(),
        Incoming::Schedule(r) => match &r.op {
            ScheduleOp::MayChange => "op=schedules.may_change".into(),
            ScheduleOp::Timer(plan) => {
                let pool = Some(plan.pool.as_str()).filter(|name| valid_pool_name(name));
                let wanted = match &plan.wanted {
                    Wanted::At(time) => format!("at:{}", printable(time.as_str())),
                    Wanted::Off => "off".into(),
                    Wanted::Cron => "cron".into(),
                };
                let (pool, job) = (pool.unwrap_or("?"), plan.job.name());
                format!("op=schedules.timer pool={pool} job={job} wanted={wanted}")
            }
            ScheduleOp::Snapshots(plan) => {
                let dataset = Some(plan.dataset.as_str()).filter(|name| valid_dataset(name));
                let keep = plan.after.as_ref().map(|policy| policy.keep.to_string());
                let (dataset, keep) = (dataset.unwrap_or("?"), keep.unwrap_or("off".into()));
                format!(
                    "op=schedules.snapshots dataset={dataset} keep={}",
                    keep.replace(' ', ",")
                )
            }
            ScheduleOp::SelfTests(plan) => {
                let whose = match &plan.whose {
                    Whose::Pool(pool) if valid_pool_name(pool) => format!("pool={pool}"),
                    Whose::Former(disk) if valid_disk_name(disk) => format!("disk={disk}"),
                    _ => "pool=?".into(),
                };
                let wanted = match &plan.time {
                    Some(time) => format!("at:{}", printable(time.as_str())),
                    None => "off".into(),
                };
                let test = plan.test.name();
                format!("op=schedules.self_tests {whose} test={test} wanted={wanted}")
            }
        },
        Incoming::Parameter(r) => match &r.op {
            ParameterOp::MayChange => "op=parameters.may_change".into(),
            ParameterOp::Change(plan) => {
                let mut line = "op=parameters.change".to_owned();
                for step in &plan.steps {
                    // A reset takes a saved value away and leaves the running one.
                    let (old, new) = match &step.value {
                        Some(value) => (Some(step.current()), printable(value)),
                        None => (
                            plan.before.get(&step.name).map(String::as_str),
                            "reset".into(),
                        ),
                    };
                    let old = old.map(printable).unwrap_or_default();
                    line += &format!(" {}={old}->{new}", printable(&step.name));
                }
                line
            }
        },
        Incoming::Share(r) => match &r.op {
            ShareOp::Scope => "op=share.scope".into(),
            ShareOp::Connections => "op=share.connections".into(),
            ShareOp::SmbUsers => "op=share.accounts".into(),
            // Only a name that exists here is safe to print, so the log has the number.
            ShareOp::SmbUser(request) => {
                let plan = &request.plan;
                format!(
                    "op=share.account uid={} action={}",
                    plan.uid,
                    plan.action.name()
                )
            }
            ShareOp::MayChangePeople => "op=share.may_change_people".into(),
            ShareOp::People(plan) => format!("op=share.people action={}", plan.action.name()),
            ShareOp::Exports(plan) => {
                format!("op=share.exports changes={}", plan.changes().len())
            }
            ShareOp::RestartNfs(_) => "op=share.restart_nfs".into(),
            ShareOp::NfsServer => "op=share.nfs_server".into(),
            ShareOp::NfsSettings(_) => "op=share.nfs_settings".into(),
            ShareOp::Samba(plan) => format!("op=share.samba changes={}", plan.changes().len()),
            ShareOp::Directory(plan) => {
                format!("op=share.directory dataset={}", known(&plan.dataset.name))
            }
        },
        Incoming::Dataset(r) => match &r.op {
            DatasetOp::Scope => "op=dataset.scope".into(),
            DatasetOp::Snapshot(plan) => {
                let dataset = known(&plan.dataset);
                format!(
                    "op=dataset.snapshot dataset={dataset} targets={}",
                    plan.targets.len()
                )
            }
            DatasetOp::Create(request) => {
                let plan = &request.plan;
                let name = known(&plan.name);
                let kind = if plan.volume.is_some() {
                    "volume"
                } else {
                    "filesystem"
                };
                format!("op=dataset.create dataset={name} type={kind}")
            }
            DatasetOp::Key(request) => {
                let plan = &request.plan;
                let name = known(&plan.name);
                format!("op=dataset.{} dataset={name}", plan.action.command())
            }
            DatasetOp::Mountpoint(plan) => {
                format!("op=dataset.mountpoint dataset={}", known(plan.dataset()))
            }
            DatasetOp::Clone(plan) => {
                if plan.well_formed() {
                    format!(
                        "op=dataset.clone snapshot={} target={}",
                        plan.snapshot.name, plan.name
                    )
                } else {
                    "op=dataset.clone snapshot=? target=?".into()
                }
            }
            DatasetOp::Destructive(plan) => {
                let op = match plan.action {
                    zino_core::change::DestructiveAction::Rollback(_) => "rollback",
                    _ => "destroy",
                };
                let target = if plan.well_formed() {
                    plan.action.name()
                } else {
                    "?"
                };
                format!("op=dataset.{op} target={target}")
            }
            DatasetOp::Compare(input) => {
                let dataset = input.dataset().unwrap_or("?");
                format!("op=dataset.compare dataset={dataset}")
            }
            DatasetOp::Files(work) => {
                let action = match work.action {
                    FileAction::Rewrite => "rewrite",
                    FileAction::Recordsize(_) => "copy",
                    FileAction::Permissions(_) => "permissions",
                };
                format!("op=dataset.{action} dataset={}", known(&work.dataset.name))
            }
            DatasetOp::Job => ASKS_FOR_JOB.into(),
            DatasetOp::StopJob(stop) => {
                format!("op=dataset.stop_job dataset={}", known(&stop.dataset.name))
            }
            DatasetOp::RestorePreview(_) => "op=dataset.restore_preview".into(),
            DatasetOp::Restore(_) => "op=dataset.restore".into(),
            DatasetOp::Property(plan) => {
                let dataset = known(&plan.dataset);
                let action = match plan.action {
                    PropertyAction::Set(_) => "set",
                    PropertyAction::Inherit => "inherit",
                    PropertyAction::Reset => "reset",
                };
                format!(
                    "op=dataset.{action} dataset={dataset} property={}",
                    plan.setting.name()
                )
            }
        },
    }
}

/// Why `serve` could not get an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreachable {
    /// No helper listens for this account.
    NotRunning,
    /// The helper did not answer in time or answered nonsense.
    NoAnswer,
}

/// Send one request to the helper at `socket`.
pub async fn call<T: Operation>(
    socket: &Path,
    request: &T,
) -> Result<Reply<T::Evidence>, Unreachable> {
    let work = async {
        let mut stream = UnixStream::connect(socket)
            .await
            .map_err(|_| Unreachable::NotRunning)?;
        // The request may carry a passphrase; reserve once so serializing never reallocates.
        let mut body = Wiped::with_capacity(MAX_REQUEST + 1);
        serde_json::to_writer(&mut body.0, request).map_err(|_| Unreachable::NoAnswer)?;
        body.0.push(b'\n');
        stream
            .write_all(&body.0)
            .await
            .map_err(|_| Unreachable::NoAnswer)?;
        drop(body);
        let mut answer = Vec::new();
        BufReader::new(stream.take(request.reply_limit()))
            .read_until(b'\n', &mut answer)
            .await
            .map_err(|_| Unreachable::NoAnswer)?;
        if !answer.ends_with(b"\n") {
            return Err(Unreachable::NoAnswer);
        }
        serde_json::from_slice::<Response>(&answer)
            .ok()
            .and_then(|r| r.check(request))
            .ok_or(Unreachable::NoAnswer)
    };
    tokio::time::timeout(request.client_timeout(), work)
        .await
        .unwrap_or(Err(Unreachable::NoAnswer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_could_forge_a_log_line_is_left_out() {
        let logged = |whose: &str| {
            let body = format!(
                r#"{{"version":7,"op":{{"self_tests":{{"test":"long","whose":{whose},"time":null,"disks":[],"files":["absent","absent"],"last":true}}}}}}"#
            );
            describe(&Incoming::decode(body.as_bytes()).ok().unwrap())
        };
        let rest = " test=long wanted=off";
        for (whose, shown) in [
            (r#"{"pool":"tank"}"#, "pool=tank"),
            (r#"{"pool":"tank\nroot"}"#, "pool=?"),
            (r#"{"former":"ata-X"}"#, "disk=ata-X"),
            (r#"{"former":"ata\nX"}"#, "pool=?"),
        ] {
            assert_eq!(
                logged(whose),
                format!("op=schedules.self_tests {shown}{rest}")
            );
        }
        let timer = |pool: &str| {
            let timer = r#"{"enabled":false,"active":false,"load":"loaded","when":"","files":[]}"#;
            let body = format!(
                r#"{{"version":7,"op":{{"timer":{{"job":"scrub","pool":"{pool}","wanted":"off","found":{{"guid":null,"weekly":{timer},"monthly":{timer},"own":"none","property":null,"cron":null,"cron_runs":false}}}}}}}}"#
            );
            describe(&Incoming::decode(body.as_bytes()).ok().unwrap())
        };
        for (pool, shown) in [("tank", "tank"), (r"a\nb", "?")] {
            let line = format!("op=schedules.timer pool={shown} job=scrub wanted=off");
            assert_eq!(timer(pool), line);
        }
    }
}
