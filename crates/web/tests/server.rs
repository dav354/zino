//! Limits of the accept loop, over real loopback connections and paused time.

use axum::Router;
use axum::body::Bytes;
use axum::extract::DefaultBodyLimit;
use axum::middleware;
use axum::routing::{get, post};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;

use zino_web::server::{CONNECTIONS, HEAD, read_body, serve};

async fn start(stop: impl Future<Output = ()> + Send + 'static) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new()
        .route("/", get(|| async { "hello" }))
        .route("/", post(|body: Bytes| async { body }))
        .layer(middleware::from_fn(read_body))
        .layer(DefaultBodyLimit::max(5));
    tokio::spawn(serve(listener, router, stop));
    address
}

const REQUEST: &[u8] = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";

#[tokio::test(start_paused = true)]
async fn silent_slow_and_idle_clients_are_disconnected() {
    let address = start(std::future::pending()).await;
    for (sent, answered) in [
        (&b""[..], false),
        (b"GET / HTTP/1.1\r\nHo", false),
        (REQUEST, true),
    ] {
        let begin = Instant::now();
        let mut client = TcpStream::connect(address).await.unwrap();
        client.write_all(sent).await.unwrap();
        let mut reply = Vec::new();
        client.read_to_end(&mut reply).await.unwrap();
        assert_eq!(reply.ends_with(b"hello"), answered);
        assert!(begin.elapsed() >= HEAD, "{:?}", begin.elapsed());
        assert!(begin.elapsed() < HEAD * 2, "{:?}", begin.elapsed());
    }
}

#[tokio::test(start_paused = true)]
async fn a_body_has_a_limit_for_its_time_and_size() {
    let address = start(std::future::pending()).await;
    for (sent, answer, end) in [
        ("4\r\n\r\nword", "200", "word"),
        ("4\r\n\r\n", "408", "Nothing ran.\n"),
        ("4\r\n\r\nwor", "408", "Nothing ran.\n"),
        ("6\r\n\r\nlonger", "413", "Nothing ran.\n"),
    ] {
        let begin = Instant::now();
        let mut client = TcpStream::connect(address).await.unwrap();
        let request = format!("POST / HTTP/1.1\r\nHost: x\r\nContent-Length: {sent}");
        client.write_all(request.as_bytes()).await.unwrap();
        let mut reply = String::new();
        client.read_to_string(&mut reply).await.unwrap();
        assert!(reply.starts_with(&format!("HTTP/1.1 {answer} ")), "{reply}");
        assert!(reply.ends_with(end), "{reply}");
        assert!(begin.elapsed() < HEAD * 2, "{:?}", begin.elapsed());
    }
}

#[tokio::test]
async fn a_client_that_reads_nothing_is_disconnected() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap().into_std();
    let same = listener.unwrap();
    let address = same.local_addr().unwrap();
    let listener = TcpListener::from_std(same.try_clone().unwrap()).unwrap();
    let router = Router::new().route("/", get(|| async { vec![0; 64 << 20] }));
    tokio::spawn(serve(listener, router, std::future::pending()));
    tokio::task::yield_now().await;
    let limit = rustix::net::sockopt::tcp_user_timeout(&same).unwrap();
    assert_eq!(u128::from(limit), HEAD.as_millis());
    // The kernel ignores paused time.
    rustix::net::sockopt::set_tcp_user_timeout(&same, 500).unwrap();
    let mut client = TcpStream::connect(address).await.unwrap();
    client.write_all(REQUEST).await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let mut reply = Vec::new();
    let end = client.read_to_end(&mut reply).await;
    assert!(end.is_err(), "{} bytes", reply.len());
}

#[tokio::test(start_paused = true)]
async fn a_client_waits_until_a_place_is_free() {
    let address = start(std::future::pending()).await;
    let mut idle = Vec::new();
    for _ in 0..CONNECTIONS {
        idle.push(TcpStream::connect(address).await.unwrap());
    }
    let begin = Instant::now();
    let mut client = TcpStream::connect(address).await.unwrap();
    client.write_all(REQUEST).await.unwrap();
    let mut reply = [0; 12];
    client.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"HTTP/1.1 200");
    assert!(begin.elapsed() >= HEAD / 2, "{:?}", begin.elapsed());
}

#[tokio::test]
async fn stopping_closes_idle_connections_and_the_port() {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let address = start(async move {
        let _ = stopped.await;
    })
    .await;
    let mut client = TcpStream::connect(address).await.unwrap();
    client.write_all(REQUEST).await.unwrap();
    let mut reply = [0; 12];
    client.read_exact(&mut reply).await.unwrap();
    stop.send(()).unwrap();
    let mut rest = Vec::new();
    client.read_to_end(&mut rest).await.unwrap();
    assert!(TcpStream::connect(address).await.is_err());
}

#[tokio::test]
async fn a_client_accepted_just_before_the_stop_is_answered() {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let address = start(async move {
        let _ = stopped.await;
    })
    .await;
    let mut client = TcpStream::connect(address).await.unwrap();
    // Let the server accept it.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    stop.send(()).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    client.write_all(REQUEST).await.unwrap();
    let mut reply = Vec::new();
    client.read_to_end(&mut reply).await.unwrap();
    assert!(reply.ends_with(b"hello"));
}
