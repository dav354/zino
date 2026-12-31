//! The accept loop. `axum::serve` limits neither connections nor waiting (ADR 0042).

use std::future::Future;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tokio::sync::Semaphore;

use crate::socket::Private;

/// Leaves file descriptors for native commands, whose usual limit is 1024.
pub const CONNECTIONS: usize = 256;
/// How long a client may take to send the head of its next request, then to send its body, and
/// how long it may leave an answer unread.
pub const HEAD: Duration = Duration::from_secs(30);
/// How long a client that connected just before the stop may take to send its request.
const LAST: Duration = Duration::from_millis(200);
/// An event stream can outlive every other response.
const DRAIN: Duration = Duration::from_secs(2);

/// The first descriptor that systemd passes, see `sd_listen_fds(3)`.
const PASSED: RawFd = 3;

/// The listener that systemd passed to this process, if it did.
///
/// # Safety
/// Nothing else in this process may own descriptor 3. So call this once, before anything opens a
/// file.
pub unsafe fn passed() -> io::Result<Option<std::net::TcpListener>> {
    let variable = |name| std::env::var(name).ok();
    let (pid, count) = (variable("LISTEN_PID"), variable("LISTEN_FDS"));
    if !is_passed(pid.as_deref(), count.as_deref(), std::process::id())? {
        return Ok(None);
    }
    // Keeps the socket from native commands, and fails if there is none.
    // SAFETY: the call takes a number and no memory; a closed descriptor is only an error.
    if unsafe { libc::fcntl(PASSED, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the descriptor is open, and the caller promises that nothing else owns it.
    usable(unsafe { OwnedFd::from_raw_fd(PASSED) }).map(Some)
}

/// Whether the variables mean this process and not one that started it.
fn is_passed(pid: Option<&str>, count: Option<&str>, own: u32) -> io::Result<bool> {
    if pid.and_then(|pid| pid.parse().ok()) != Some(own) {
        return Ok(false);
    }
    match count {
        None | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(io::Error::other("systemd passed more than one socket")),
    }
}

fn usable(socket: OwnedFd) -> io::Result<std::net::TcpListener> {
    let listening = rustix::net::sockopt::socket_acceptconn(&socket)?;
    let listener = std::net::TcpListener::from(socket);
    // Fails for a Unix socket.
    let address = listener.local_addr()?;
    if !listening {
        return Err(io::Error::other(format!("{address} does not listen")));
    }
    if !address.ip().is_loopback() {
        return Err(io::Error::other(format!(
            "{address} is reachable from the network. Zino listens only on loopback"
        )));
    }
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Where connections come from.
pub trait Listener {
    type Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static;

    /// hyper has no limit for writing.
    fn limit_unread_answers(&self) -> io::Result<()>;

    fn accept(&self) -> impl Future<Output = io::Result<Self::Stream>>;
}

impl Listener for TcpListener {
    type Stream = TcpStream;

    fn limit_unread_answers(&self) -> io::Result<()> {
        // Accepted connections inherit it.
        rustix::net::sockopt::set_tcp_user_timeout(self, HEAD.as_millis() as u32)?;
        Ok(())
    }

    async fn accept(&self) -> io::Result<TcpStream> {
        TcpListener::accept(self).await.map(|(stream, _)| stream)
    }
}

impl Listener for Private {
    type Stream = UnixStream;

    fn limit_unread_answers(&self) -> io::Result<()> {
        // The kernel has no such limit here, and the account could only lock out itself.
        Ok(())
    }

    async fn accept(&self) -> io::Result<UnixStream> {
        Private::accept(self).await
    }
}

/// Serve until `stop` ends, then let running responses finish for a moment.
pub async fn serve(listener: impl Listener, router: Router, stop: impl Future<Output = ()>) {
    let places = Arc::new(Semaphore::new(CONNECTIONS));
    let running = GracefulShutdown::new();
    if let Err(error) = listener.limit_unread_answers() {
        eprintln!("zino: cannot limit clients that read nothing: {error}");
    }
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(HEAD);
    let mut stop = std::pin::pin!(stop);
    loop {
        // Clients beyond the limit wait in the queue of the kernel.
        let next = async {
            let place = places.clone().acquire_owned().await;
            (listener.accept().await, place)
        };
        let (accepted, place) = tokio::select! {
            next = next => next,
            () = &mut stop => break,
        };
        let stream = match accepted {
            Ok(stream) => stream,
            Err(error) => {
                eprintln!("zino: cannot accept a connection: {error}");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let service = TowerToHyperService::new(router.clone());
        let connection = running.watch(http.serve_connection(TokioIo::new(stream), service));
        tokio::spawn(async move {
            let _place = place;
            // A client that leaves or stalls is no fault of the server.
            let _ = connection.await;
        });
    }
    drop(listener);
    // The shutdown closes every connection without a request, even one accepted just now.
    tokio::time::sleep(LAST).await;
    let _ = tokio::time::timeout(DRAIN, running.shutdown()).await;
}

/// Read the whole body before the request goes on. hyper limits only the time for the head.
pub async fn read_body(request: Request, next: Next) -> Response {
    let (head, body) = request.into_parts();
    let whole = Bytes::from_request(Request::from_parts(head.clone(), body), &());
    let refused = match tokio::time::timeout(HEAD, whole).await {
        Ok(Ok(body)) => return next.run(Request::from_parts(head, body.into())).await,
        Ok(Err(error)) => error.status(),
        Err(_) => StatusCode::REQUEST_TIMEOUT,
    };
    let close = [(header::CONNECTION, "close")];
    (
        refused,
        close,
        "The request is incomplete or too large. Nothing ran.\n",
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::os::unix::net::UnixListener;

    use super::*;

    #[test]
    fn only_a_socket_for_this_process_is_taken() {
        let own = |count| is_passed(Some("7"), count, 7);
        assert!(own(Some("1")).unwrap());
        assert!(!own(Some("0")).unwrap());
        assert!(!own(None).unwrap());
        for count in ["2", "-1", "x", ""] {
            assert!(own(Some(count)).is_err(), "{count}");
        }
        // Inherited from a parent that systemd started.
        for pid in [None, Some("8"), Some("")] {
            assert!(!is_passed(pid, Some("1"), 7).unwrap());
        }
    }

    #[test]
    fn a_listener_outside_loopback_is_refused() {
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = local.local_addr().unwrap();
        assert_eq!(usable(local.into()).unwrap().local_addr().unwrap(), address);
        let open = TcpListener::bind("0.0.0.0:0").unwrap();
        let refused = usable(open.into()).unwrap_err().to_string();
        assert!(refused.contains("0.0.0.0:") && refused.contains("only on loopback"));
    }

    #[test]
    fn other_sockets_are_refused() {
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(local.local_addr().unwrap()).unwrap();
        assert!(usable(client.into()).is_err());
        assert!(usable(UdpSocket::bind("127.0.0.1:0").unwrap().into()).is_err());
        let path = std::env::temp_dir().join(format!("zino-unix-{}", std::process::id()));
        let unix = UnixListener::bind(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(usable(unix.into()).is_err());
    }
}
