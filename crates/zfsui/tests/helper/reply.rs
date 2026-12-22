//! A socket peer can fail independently of the helper's command.

use super::*;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

async fn answer(body: &[u8]) -> Result<helper::Reply<Payload>, Unreachable> {
    let scratch = Scratch::new();
    let socket = scratch.0.join("reply.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let peer = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut line = Vec::new();
        BufReader::new(&mut stream)
            .read_until(b'\n', &mut line)
            .await
            .unwrap();
        stream.write_all(body).await.unwrap();
    };
    let request = DatasetRequest::new(
        media(),
        DatasetOp::Snapshot(Snapshot {
            dataset: "tank/media".into(),
            name: "s".into(),
            recursive: false,
            targets: vec![snapshot::target("tank/media", &media().guid)],
        }),
    );
    tokio::join!(peer, helper::call(&socket, &request)).1
}

#[tokio::test]
async fn only_complete_matching_evidence_confirms_a_write() {
    let ok = json!({"read_only":false,"payload":{"created":{"tank/media@s":1}}});
    assert!(
        answer(format!("{ok}\n").as_bytes())
            .await
            .unwrap()
            .result
            .is_ok()
    );
    for wrong in [
        json!({"read_only":false}),
        json!({"ok":true,"read_only":false,"payload":{"created":{"tank/media@s":1}}}),
        json!({"read_only":true,"payload":{"created":{"tank/media@s":1}}}),
        json!({"read_only":false,"payload":{"created":{"tank/media@other":1}}}),
        json!({"read_only":false,"payload":{"rows":[]}}),
        json!({"read_only":false,"payload":{"created":{"tank/media@s":1},"rows":[]}}),
    ] {
        assert_eq!(
            answer(format!("{wrong}\n").as_bytes()).await,
            Err(Unreachable::NoAnswer)
        );
    }
    assert_eq!(
        answer(ok.to_string().as_bytes()).await,
        Err(Unreachable::NoAnswer)
    );
    let oversized = format!("{ok}{}\n", " ".repeat(16 * 1024));
    assert_eq!(
        answer(oversized.as_bytes()).await,
        Err(Unreachable::NoAnswer)
    );
}

#[tokio::test(start_paused = true)]
async fn a_silent_peer_times_out_without_a_retry() {
    let scratch = Scratch::new();
    let socket = scratch.0.join("reply.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let peer = async {
        let (_stream, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(41)).await;
    };
    let request = Request::hello();
    let (_, reply) = tokio::join!(peer, helper::call(&socket, &request));
    assert_eq!(reply, Err(Unreachable::NoAnswer));
}

#[tokio::test]
async fn a_disconnected_client_does_not_hide_the_operation_log() {
    let scratch = Scratch::new();
    let listen = scratch.listen(own_uid());
    let (mut client, stream) = tokio::net::UnixStream::pair().unwrap();
    client
        .write_all(b"{\"version\":1,\"op\":\"hello\"}\n")
        .await
        .unwrap();
    drop(client);
    let log = helper::answer(&Fake::new(&["idle"]), &listen, stream)
        .await
        .unwrap();
    assert!(
        log.ends_with("op=hello pool=? result=done reply=undelivered"),
        "{log}"
    );
}
