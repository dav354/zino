//! Bytes that a peer sends to the helper, through the socket.
#![no_main]

use std::path::PathBuf;

use libfuzzer_sys::{Corpus, fuzz_target};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use zino_core::change::in_subtree;
use zino_core::parameter::change::{FIXED, read};
use zino_core::schedule::timer::{JOBS, Own, of_openzfs};
use zino_fuzz::{GRANT, Host, block_on, grant, with_request};
use zino_helper::{Grants, Listen, MAX_REQUEST, Operation, Peer, Response, answer};

fuzz_target!(|input: &[u8]| -> Corpus {
    // More would only wait in the socket: the helper reads no further.
    if input.len() > MAX_REQUEST + 1 {
        return Corpus::Reject;
    }
    for read_only in [true, false] {
        block_on(ask(input, read_only));
    }
    Corpus::Keep
});

async fn ask(input: &[u8], read_only: bool) {
    let uid = Peer::current().uid;
    let listen = Listen {
        socket: PathBuf::new(),
        operator: uid,
        directory_owner: uid,
        read_only,
        grants: Grants::dataset(grant())
            .with_shares(true)
            .with_schedules(true)
            .with_upgrades(&["tank".to_owned()])
            .with_parameters(true),
        sign_in: true,
    };
    let host = Host::default();
    let (mut peer, stream) = UnixStream::pair().unwrap();
    peer.write_all(input).await.unwrap();
    if !input.contains(&b'\n') {
        // Otherwise the helper waits for the rest.
        peer.shutdown().await.unwrap();
    }
    let mut body = Vec::new();
    let (log, _) = tokio::join!(answer(&host, &listen, stream), peer.read_to_end(&mut body));

    let response: Response = serde_json::from_slice(&body).expect("one answer to every input");
    assert!(body.ends_with(b"\n"));
    assert_eq!(response.read_only, read_only);
    // `serve` always ends its line, so what it makes of a refused rest does not matter.
    let end = input.iter().position(|b| *b == b'\n').unwrap_or(0);
    let line = &input[..end];
    with_request!(line, request => {
        assert!(request.evidence(response).is_some(), "`serve` does not believe {body:?}");
    });
    if let Some(log) = log {
        assert!(
            log.chars().all(|c| c == ' ' || c.is_ascii_graphic()),
            "{log:?}"
        );
        assert!(!log.contains("undelivered"), "{log}");
    }
    let module = host.module.into_inner().unwrap();
    if let Some(own) = module.and_then(|module| module.own()) {
        assert!(!read_only && read(&own).is_some(), "{own}");
    }
    let timers = host.timers.into_inner().unwrap();
    if let Some(timers) = &timers {
        for entry in std::fs::read_dir(&timers.units.dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let timer = name.strip_suffix(".d").expect("only directories of timers");
            let carriers = JOBS.map(|job| job.carrier("tank"));
            assert!(!read_only && carriers.iter().any(|name| name == timer));
            let own = timers.units.files().unwrap().read(timer).unwrap();
            assert!(matches!(own, Own::Time(_)), "{own:?}");
        }
    }
    for command in host.commands.into_inner().unwrap() {
        assert!(!read_only, "{command:?}");
        if command == ["replace"] {
            continue;
        }
        if command == ["upgrade", "tank"] {
            continue;
        }
        if command[0] == "parameter" {
            assert_ne!(command[1], FIXED);
            continue;
        }
        if timers.is_some() {
            let last = command.last().unwrap();
            let ours = last == "tank" || of_openzfs(last) && last.ends_with("@tank.timer");
            assert!(ours || command == ["daemon-reload"], "{command:?}");
            continue;
        }
        let end = command.iter().position(|arg| arg == "--");
        let names = &command[end.expect("options have an end") + 1..];
        let inside = |name: &String| in_subtree(name.split('@').next().unwrap(), GRANT);
        let pool = ["scrub", "trim"].contains(&command[0].as_str()) && names == ["tank"];
        // `set` and `inherit` name the property first.
        let property = usize::from(["set", "inherit"].contains(&command[0].as_str()));
        assert!(pool || names[property..].iter().all(inside), "{command:?}");
    }
}
