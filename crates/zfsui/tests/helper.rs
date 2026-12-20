//! The write helper's validation and socket, without root or ZFS.

mod common;

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use common::{ok, stage};
use zfsui::helper::{self, Listen, Reason, Request, Response, Root, StartError, Unreachable};
use zfsui::host::Run;
use zfsui::maintenance::{Observed, Op, observe};
use zfsui::zpool::ReadError;

/// Answers status from a list of guest stages, one per call, and records every command.
struct Fake {
    statuses: Mutex<Vec<Run>>,
    commands: Mutex<Vec<Vec<String>>>,
    command: Run,
}

impl Fake {
    fn new(statuses: &[&str]) -> Self {
        Self {
            statuses: Mutex::new(statuses.iter().rev().map(|s| stage(s)).collect()),
            commands: Mutex::new(Vec::new()),
            command: ok(b""),
        }
    }

    fn commands(&self) -> Vec<Vec<String>> {
        self.commands.lock().unwrap().clone()
    }
}

impl Root for Fake {
    async fn status(&self) -> Run {
        let mut statuses = self.statuses.lock().unwrap();
        if statuses.len() > 1 {
            statuses.pop().unwrap()
        } else {
            statuses[0].clone()
        }
    }

    async fn zpool(&self, args: Vec<String>) -> Run {
        self.commands.lock().unwrap().push(args);
        self.command.clone()
    }
}

fn observed(name: &str) -> Observed {
    observe(stage(name).capture(), "tank").unwrap().unwrap()
}

fn line(request: &Request) -> Vec<u8> {
    serde_json::to_vec(request).unwrap()
}

async fn ask(root: &Fake, read_only: bool, body: &[u8]) -> Response {
    helper::handle(root, read_only, body).await
}

#[tokio::test]
async fn hello_reports_the_mode_and_runs_nothing() {
    let root = Fake::new(&["idle"]);
    for read_only in [false, true] {
        let response = ask(&root, read_only, &line(&Request::hello())).await;
        assert!(response.ok);
        assert_eq!(response.read_only, read_only);
    }
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn malformed_and_unknown_requests_run_nothing() {
    let root = Fake::new(&["scrub-running"]);
    let running = observed("scrub-running");
    let mut hello_with_pool = Request::hello();
    hello_with_pool.pool = Some("tank".into());
    let mut future = Request::apply(Op::ScrubPause, "tank", running.clone());
    future.version = 2;
    let mut unknown = Request::apply(Op::ScrubPause, "tank", running.clone());
    unknown.op = "zfs.destroy".into();
    let mut option = Request::apply(Op::ScrubPause, "-h", running.clone());
    option.pool = Some("-h".into());
    let mut no_expect = Request::apply(Op::ScrubPause, "tank", running.clone());
    no_expect.expect = None;
    let cases: Vec<(Vec<u8>, Reason)> = vec![
        (b"not json".to_vec(), Reason::BadRequest),
        (
            br#"{"version":1,"op":"hello","argv":["rm"]}"#.to_vec(),
            Reason::BadRequest,
        ),
        (line(&hello_with_pool), Reason::BadRequest),
        (line(&future), Reason::UnsupportedVersion),
        (line(&unknown), Reason::UnknownOperation),
        (line(&option), Reason::InvalidPool),
        (line(&no_expect), Reason::BadRequest),
    ];
    for (body, reason) in cases {
        let response = ask(&root, false, &body).await;
        assert!(!response.ok);
        assert_eq!(
            response.reason,
            Some(reason),
            "{}",
            String::from_utf8_lossy(&body)
        );
    }
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn a_valid_pause_runs_one_fixed_command_and_reports_the_new_state() {
    let root = Fake::new(&["scrub-running", "scrub-paused"]);
    let request = Request::apply(Op::ScrubPause, "tank", observed("scrub-running"));
    let response = ask(&root, false, &line(&request)).await;
    assert!(response.ok, "{response:?}");
    assert_eq!(root.commands(), [["scrub", "-p", "--", "tank"]]);
    assert_eq!(response.observed, Some(observed("scrub-paused")));
}

#[tokio::test]
async fn stale_wrong_and_disallowed_requests_are_refused_with_the_current_state() {
    // The scrub was paused over SSH after the plan was made.
    let root = Fake::new(&["scrub-paused"]);
    let stale = Request::apply(Op::ScrubPause, "tank", observed("scrub-running"));
    let response = ask(&root, false, &line(&stale)).await;
    assert_eq!(response.reason, Some(Reason::Stale));
    assert_eq!(response.observed, Some(observed("scrub-paused")));

    let current = observed("scrub-paused");
    let not_allowed = Request::apply(Op::ScrubPause, "tank", current.clone());
    assert_eq!(
        ask(&root, false, &line(&not_allowed)).await.reason,
        Some(Reason::NotAllowed)
    );

    let mut other_guid = current.clone();
    other_guid.guid = "42".into();
    let replaced = Request::apply(Op::ScrubStop, "tank", other_guid);
    assert_eq!(
        ask(&root, false, &line(&replaced)).await.reason,
        Some(Reason::IdentityChanged)
    );

    let missing = Request::apply(Op::ScrubStop, "archive", current.clone());
    assert_eq!(
        ask(&root, false, &line(&missing)).await.reason,
        Some(Reason::UnknownPool)
    );

    let read_only = Request::apply(Op::ScrubStop, "tank", current);
    assert_eq!(
        ask(&root, true, &line(&read_only)).await.reason,
        Some(Reason::ReadOnly)
    );
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn unreadable_status_and_failed_commands_never_report_success() {
    let mut root = Fake::new(&["scrub-running"]);
    root.statuses = Mutex::new(vec![Run::Error(ReadError::Denied)]);
    let request = Request::apply(Op::ScrubStop, "tank", observed("scrub-running"));
    assert_eq!(
        ask(&root, false, &line(&request)).await.reason,
        Some(Reason::StatusFailed)
    );
    assert!(root.commands().is_empty());

    let mut failing = Fake::new(&["scrub-running"]);
    failing.command = Run::Error(ReadError::CommandFailed);
    let response = ask(&failing, false, &line(&request)).await;
    assert!(!response.ok);
    assert_eq!(response.reason, Some(Reason::CommandFailed));
    assert_eq!(response.observed, Some(observed("scrub-running")));
    assert_eq!(failing.commands().len(), 1);
}

#[tokio::test]
async fn every_operation_uses_its_fixed_arguments() {
    for (op, stage_name, args) in [
        (Op::ScrubStart, "idle", vec!["scrub", "--", "tank"]),
        (
            Op::ScrubStop,
            "scrub-paused",
            vec!["scrub", "-s", "--", "tank"],
        ),
        (Op::TrimStart, "idle", vec!["trim", "--", "tank"]),
        (
            Op::TrimSuspend,
            "trim-running",
            vec!["trim", "-s", "--", "tank"],
        ),
        (
            Op::TrimCancel,
            "trim-suspended",
            vec!["trim", "-c", "--", "tank"],
        ),
    ] {
        let root = Fake::new(&[stage_name]);
        let response = ask(
            &root,
            false,
            &line(&Request::apply(op, "tank", observed(stage_name))),
        )
        .await;
        assert!(response.ok, "{op:?}: {response:?}");
        assert_eq!(root.commands(), [args], "{op:?}");
    }
}

/// A fresh directory for one socket test, removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zfsui-helper-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn listen(&self, operator: u32) -> Listen {
        let owner = std::fs::metadata(&self.0).unwrap().uid();
        Listen {
            socket: self.0.join("run").join(format!("{operator}.sock")),
            operator,
            directory_owner: owner,
            read_only: false,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A directory this process creates carries its UID.
fn own_uid() -> u32 {
    let scratch = Scratch::new();
    std::fs::metadata(&scratch.0).unwrap().uid()
}

#[tokio::test]
async fn the_socket_serves_its_operator_and_disappears_on_stop() {
    let scratch = Scratch::new();
    let listen = scratch.listen(own_uid());
    let listener = helper::bind(&listen).unwrap();
    let meta = std::fs::metadata(&listen.socket).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let dir = std::fs::metadata(listen.socket.parent().unwrap()).unwrap();
    assert_eq!(dir.permissions().mode() & 0o777, 0o755);
    // A second helper refuses while this one answers.
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let socket = listen.socket.clone();
    let log = std::sync::Arc::new(Mutex::new(Vec::new()));
    let entries = log.clone();
    let server = tokio::spawn(async move {
        let root = Fake::new(&["scrub-running", "scrub-paused"]);
        helper::serve(
            &root,
            &listen,
            listener,
            async {
                let _ = stopped.await;
            },
            |l| entries.lock().unwrap().push(l),
        )
        .await;
    });
    let hello = helper::call(&socket, &Request::hello()).await.unwrap();
    assert!(hello.ok && !hello.read_only);
    let second = scratch.listen(own_uid());
    assert!(matches!(
        helper::bind(&second),
        Err(StartError::AlreadyRunning)
    ));
    let mut pause = Request::apply(Op::ScrubPause, "tank", observed("scrub-running"));
    assert!(helper::call(&socket, &pause).await.unwrap().ok);
    pause.pool = Some("tank\nforged".into());
    pause.op = "forged\u{1b}[2J".into();
    assert!(!helper::call(&socket, &pause).await.unwrap().ok);
    stop.send(()).unwrap();
    server.await.unwrap();
    assert!(!socket.exists(), "the socket is removed on stop");
    assert_eq!(
        helper::call(&socket, &Request::hello()).await,
        Err(Unreachable::NotRunning)
    );
    let log = log.lock().unwrap();
    assert!(
        log.iter()
            .all(|l| !l.contains("forged") && !l.contains(char::is_control))
    );
    assert!(
        log.iter()
            .any(|l| l.ends_with("op=scrub.pause pool=tank result=done")),
        "{log:?}"
    );
}

#[tokio::test]
async fn other_peers_are_refused_before_reading_their_request() {
    let scratch = Scratch::new();
    let me = own_uid();
    // Pretend the helper serves someone else; this test's process is then a stranger.
    let listen = Listen {
        operator: me + 1,
        ..scratch.listen(me)
    };
    let (ours, theirs) = tokio::net::UnixStream::pair().unwrap();
    let root = Fake::new(&["scrub-running"]);
    let entry = helper::answer(&root, &listen, theirs).await.unwrap();
    assert_eq!(entry, format!("refused peer uid={me}"));
    let mut ours = ours;
    let mut body = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut ours, &mut body)
        .await
        .unwrap();
    let response: Response = serde_json::from_str(&body).unwrap();
    assert_eq!(response.reason, Some(Reason::WrongPeer));
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn unsafe_directories_and_stale_sockets() {
    let scratch = Scratch::new();
    let listen = scratch.listen(own_uid());
    let dir = listen.socket.parent().unwrap().to_owned();
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(matches!(
        helper::bind(&listen),
        Err(StartError::UnsafeDirectory)
    ));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let wrong_owner = Listen {
        directory_owner: listen.directory_owner + 1,
        ..scratch.listen(own_uid())
    };
    assert!(matches!(
        helper::bind(&wrong_owner),
        Err(StartError::UnsafeDirectory)
    ));
    // A socket left behind by a killed helper is replaced.
    drop(std::os::unix::net::UnixListener::bind(&listen.socket).unwrap());
    assert!(listen.socket.exists());
    assert!(helper::bind(&listen).is_ok());
    // A symlink in place of the directory is refused.
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let via_link = Listen {
        socket: link.join("x.sock"),
        ..scratch.listen(own_uid())
    };
    assert!(matches!(
        helper::bind(&via_link),
        Err(StartError::UnsafeDirectory)
    ));
}
