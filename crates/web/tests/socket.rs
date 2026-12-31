//! The socket of a run by hand, in a directory of the test instead of `/run/user/UID`.

use std::fs::{self, DirBuilder, File, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::os::unix::net;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::routing::get;
use rustix::fs::FlockOperation;
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use zino_web::server::serve;
use zino_web::socket::{StartError, bind};

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("zino-run-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }

    fn socket(&self) -> PathBuf {
        self.0.join("zino.sock")
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn own() -> u32 {
    rustix::process::getuid().as_raw()
}

fn message(directory: &Path, account: u32) -> String {
    bind(directory, account).unwrap_err().to_string()
}

#[tokio::test]
async fn it_answers_its_own_account_and_leaves_nothing_behind() {
    let run = Directory::new("serve");
    let private = bind(&run.0, own()).unwrap();
    assert_eq!(private.path(), run.socket());
    let mode = fs::symlink_metadata(run.socket())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o7777, 0o600);

    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let router = Router::new().route("/", get(|| async { "hello" }));
    let serving = tokio::spawn(serve(private, router, async move {
        let _ = stopped.await;
    }));
    let mut client = UnixStream::connect(run.socket()).await.unwrap();
    let request = b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
    client.write_all(request).await.unwrap();
    let mut reply = Vec::new();
    client.read_to_end(&mut reply).await.unwrap();
    assert!(reply.ends_with(b"hello"));
    stop.send(()).unwrap();
    serving.await.unwrap();
    assert_eq!(fs::read_dir(&run.0).unwrap().count(), 0);
}

#[tokio::test]
async fn a_socket_that_a_killed_process_left_is_replaced() {
    let run = Directory::new("left");
    drop(net::UnixListener::bind(run.socket()).unwrap());
    let refused = net::UnixStream::connect(run.socket()).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::ConnectionRefused);
    let _private = bind(&run.0, own()).unwrap();
    net::UnixStream::connect(run.socket()).unwrap();
}

#[tokio::test]
async fn a_second_start_names_the_first_and_changes_nothing() {
    let run = Directory::new("second");
    let first = bind(&run.0, own()).unwrap();
    let text = message(&run.0, own());
    let own_process = format!("process {} already listens", std::process::id());
    assert!(text.starts_with(&own_process), "{text}");
    net::UnixStream::connect(run.socket()).unwrap();
    drop(first);
    assert!(!run.socket().exists());
}

#[tokio::test]
async fn a_process_that_answers_nobody_does_not_hang_the_next_start() {
    let run = Directory::new("full");
    let flags = SocketFlags::NONBLOCK;
    let socket =
        || rustix::net::socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None).unwrap();
    let address = SocketAddrUnix::new(run.socket()).unwrap();
    let busy = socket();
    rustix::net::bind(&busy, &address).unwrap();
    rustix::net::listen(&busy, 0).unwrap();
    let mut waiting = Vec::new();
    while let (client, Ok(())) = {
        let client = socket();
        let connected = rustix::net::connect(&client, &address);
        (client, connected)
    } {
        waiting.push(client);
    }
    let error = bind(&run.0, own()).unwrap_err();
    assert!(matches!(error, StartError::Running(_, None)), "{error}");
    assert!(run.socket().exists());
}

#[tokio::test]
async fn two_starts_at_once_do_not_replace_the_same_leftover() {
    let run = Directory::new("both");
    drop(net::UnixListener::bind(run.socket()).unwrap());
    let other = File::open(&run.0).unwrap();
    rustix::fs::flock(&other, FlockOperation::LockExclusive).unwrap();
    let error = bind(&run.0, own()).unwrap_err();
    assert!(matches!(error, StartError::Running(_, None)), "{error}");
    drop(other);
    bind(&run.0, own()).unwrap();
}

#[tokio::test]
async fn an_older_process_does_not_remove_the_socket_of_a_later_one() {
    let run = Directory::new("later");
    let older = bind(&run.0, own()).unwrap();
    // As when the last session ends and the directory goes with it.
    fs::remove_file(run.socket()).unwrap();
    let _later = bind(&run.0, own()).unwrap();
    drop(older);
    net::UnixStream::connect(run.socket()).unwrap();
}

#[tokio::test]
async fn an_unsafe_directory_is_refused() {
    let run = Directory::new("unsafe");
    let real = run.0.join("real");
    DirBuilder::new().mode(0o700).create(&real).unwrap();

    let missing = bind(&run.0.join("missing"), own()).unwrap_err();
    assert!(matches!(missing, StartError::NoDirectory(_)), "{missing}");
    symlink(&real, run.0.join("link")).unwrap();
    assert!(message(&run.0.join("link"), own()).contains("is a link or a file"));
    File::create(run.0.join("file")).unwrap();
    assert!(message(&run.0.join("file"), own()).contains("is a link or a file"));
    assert!(message(&real, own() + 1).contains("belongs to another account"));
    for mode in [0o770, 0o702] {
        fs::set_permissions(&real, Permissions::from_mode(mode)).unwrap();
        assert!(message(&real, own()).contains("can be changed by one"));
    }
    assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
}

#[tokio::test]
async fn anything_but_an_own_socket_stays_and_is_named() {
    let run = Directory::new("foreign");
    File::create(run.0.join("target")).unwrap();
    File::create(run.socket()).unwrap();
    assert!(message(&run.0, own()).contains("zino.sock is not a socket of this account"));
    fs::remove_file(run.socket()).unwrap();
    // A link to a dead socket would otherwise look like a leftover.
    drop(net::UnixListener::bind(run.0.join("dead")).unwrap());
    for target in ["target", "dead", "nowhere"] {
        symlink(run.0.join(target), run.socket()).unwrap();
        assert!(message(&run.0, own()).contains("is not a socket of this account"));
        assert!(run.socket().is_symlink());
        fs::remove_file(run.socket()).unwrap();
    }
}
