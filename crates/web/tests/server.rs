//! Limits of the accept loop, over real loopback connections and paused time.

use axum::Router;
use axum::routing::get;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;

use zino_web::server::{CONNECTIONS, HEAD, serve};

async fn start(stop: impl Future<Output = ()> + Send + 'static) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = Router::new().route("/", get(|| async { "hello" }));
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
