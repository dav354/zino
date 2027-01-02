//! What the socket accepts, sends and logs around one operation.

use super::*;
use crate::common::helper::{ENCRYPTED, key_query, key_reading, key_request, set_passphrase};
use zino_core::change::{Destructive, DestructiveAction};
use zino_core::native::NativeText;
use zino_helper::{MAX_REQUEST, SettingsOp, SettingsRequest, SignInRequest};

/// Send `body` and keep the connection open; return the log entry.
async fn send(root: &Fake, grants: Grants, body: &[u8]) -> String {
    let scratch = Scratch::new();
    let listen = Listen {
        grants,
        ..scratch.listen(own_uid())
    };
    let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut client, body)
        .await
        .unwrap();
    helper::answer(root, &listen, server)
        .await
        .unwrap()
        .to_string()
}

#[test]
fn each_account_has_its_own_socket_in_the_root_owned_directory() {
    let path = helper::socket_path(1000);
    assert_eq!(path, std::path::Path::new("/run/zino/1000.sock"));
}

#[tokio::test]
async fn a_client_that_keeps_sending_is_not_waiting_for_its_answer() {
    let root = Fake::inventory(&["idle"]);
    let doc = key_reading(&root, "prompt", "on");
    root.set(key_query(), common::ok(&serde_json::to_vec(&doc).unwrap()));
    let mut request = key_request(&doc, "load");
    set_passphrase(&mut request, "fixture-not-a-real-key");
    let two = format!("{request}\n{request}\n");
    let log = send(&root, Grants::dataset(media()), two.as_bytes()).await;
    assert!(log.ends_with("result=not_allowed"), "{log}");
    assert!(root.commands().is_empty());
}

#[tokio::test]
async fn the_log_tells_a_rollback_from_a_destroy() {
    let snapshot = format!("{ENCRYPTED}@daily");
    for (action, expected) in [
        (
            DestructiveAction::Rollback(snapshot.clone()),
            format!("op=dataset.rollback target={snapshot} "),
        ),
        (
            DestructiveAction::Dataset(ENCRYPTED.into()),
            format!("op=dataset.destroy target={ENCRYPTED} "),
        ),
    ] {
        let plan = Destructive {
            action,
            dataset: snapshot::target(ENCRYPTED, "1"),
            snapshots: Vec::new(),
            rollback_to: None,
            reclaim: None,
        };
        let request = DatasetRequest::new(media(), DatasetOp::Destructive(plan));
        let body = format!("{}\n", serde_json::to_string(&request).unwrap());
        let root = Fake::inventory(&["idle"]);
        let log = send(&root, Grants::dataset(media()), body.as_bytes()).await;
        assert!(log.contains(&expected), "{log}");
    }
}

#[tokio::test]
async fn a_request_fits_exactly_when_the_helper_can_read_it() {
    // The limit includes the newline.
    for (bytes, fits) in [(MAX_REQUEST, true), (MAX_REQUEST + 1, false)] {
        let mut request = Request::apply(Op::ScrubStart, "", observed("idle"));
        let empty = serde_json::to_vec(&request).unwrap().len() + 1;
        request.pool = Some("x".repeat(bytes - empty));
        assert_eq!(helper::fits(&request), fits, "{bytes}");
        let mut body = line(&request);
        body.push(b'\n');
        assert_eq!(body.len(), bytes);
        let log = send(&Fake::new(&["idle"]), Grants::default(), &body).await;
        assert_eq!(log != "refused unreadable request", fits, "{log}");
    }
}

#[tokio::test]
async fn an_answer_above_the_limit_is_not_sent() {
    // Room for the text of a failed command beside the longest payload.
    const LIMIT: usize = MAX_REQUEST + 4 * NativeText::MAX_BYTES;
    for (bytes, delivered) in [(LIMIT, true), (LIMIT + 1, false)] {
        // No pool can have this name, but the answer still repeats the grant.
        let answer = |name: String| {
            let grant = Grant { name, ..media() };
            let response = Response {
                read_only: false,
                reason: None,
                payload: Payload::Scope(Scope {
                    unavailable: [(grant.name.clone(), Reason::StatusFailed)].into(),
                    ..Scope::default()
                }),
                native: None,
            };
            (grant, serde_json::to_vec(&response).unwrap().len() + 1)
        };
        let (_, empty) = answer(String::new());
        let (grant, length) = answer("x".repeat(bytes - empty));
        assert_eq!(length, bytes);
        let body = format!(
            "{}\n",
            serde_json::to_string(&DatasetRequest::scope()).unwrap()
        );
        let root = Fake::inventory(&["idle"]);
        let log = send(&root, Grants::dataset(grant), body.as_bytes()).await;
        assert!(log.contains("result=done"), "{log}");
        assert_eq!(!log.ends_with("reply=undelivered"), delivered, "{log}");
    }
}

#[tokio::test]
async fn the_history_quotes_a_command_that_failed() {
    let mut root = Fake::new(&["scrub-running"]);
    root.command = Run::Error(ReadError::CommandFailed);
    let root = root.saying("cannot scrub\npool is suspended");
    let scratch = Scratch::new();
    let listen = scratch.listen(own_uid());
    let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
    let request = Request::apply(Op::ScrubStop, "tank", observed("scrub-running"));
    let mut body = line(&request);
    body.push(b'\n');
    tokio::io::AsyncWriteExt::write_all(&mut client, &body)
        .await
        .unwrap();
    let entry = helper::answer(&root, &listen, server).await.unwrap();
    // The line of the log stays one line.
    assert!(!entry.contains("suspended"), "{entry}");
    let change = entry.change.unwrap();
    assert_eq!(change.objects, ["tank"]);
    assert_eq!(change.error.unwrap(), "cannot scrub\npool is suspended");
}

#[tokio::test(start_paused = true)]
async fn answers_about_people_say_whether_the_helper_is_read_only() {
    let root = Fake::inventory(&["idle"]);
    let sign_in = SignInRequest::new("ada".into(), "correct".to_owned().into());
    let settings = SettingsRequest::new("ada", SettingsOp::Read);
    let bodies = [
        serde_json::to_vec(&sign_in).unwrap(),
        serde_json::to_vec(&settings).unwrap(),
    ];
    for (read_only, body) in [false, true]
        .iter()
        .flat_map(|r| bodies.iter().map(move |b| (r, b)))
    {
        let scratch = Scratch::new();
        let listen = Listen {
            read_only: *read_only,
            sign_in: true,
            ..scratch.listen(own_uid())
        };
        let (mut client, server) = tokio::net::UnixStream::pair().unwrap();
        let body = [body.as_slice(), b"\n"].concat();
        tokio::io::AsyncWriteExt::write_all(&mut client, &body)
            .await
            .unwrap();
        helper::answer(&root, &listen, server).await;
        let mut answer = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut client, &mut answer)
            .await
            .unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&answer).unwrap();
        assert_eq!(answer["read_only"], *read_only, "{answer}");
    }
}
