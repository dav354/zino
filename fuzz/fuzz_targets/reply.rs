//! Bytes that a helper answers to a request of `serve`: one line with the request, then the answer.
#![no_main]

use std::os::linux::net::SocketAddrExt;
use std::os::unix::net;
use std::path::PathBuf;

use libfuzzer_sys::{Corpus, fuzz_target};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use zino_fuzz::{block_on, with_request};
use zino_helper::{Operation, Response, Unreachable, call};

fuzz_target!(|input: &[u8]| -> Corpus {
    let Some(end) = input.iter().position(|b| *b == b'\n') else {
        return Corpus::Reject;
    };
    let (line, body) = (&input[..end], &input[end + 1..]);
    let mut known = Corpus::Reject;
    with_request!(line, request => {
        known = Corpus::Keep;
        let asked = serde_json::to_value(&request).unwrap();
        let reads = asked["version"] == 3
            || asked["version"] == 5
            || ["hello", "scope", "job", "nfs_server", "may_change"].iter().any(|op| asked["op"] == *op);
        block_on(check(&request, reads, body));
    });
    known
});

async fn check<T: Operation<Evidence: PartialEq + std::fmt::Debug>>(
    request: &T,
    reads: bool,
    body: &[u8],
) {
    let reply = believed(request, body).await;
    let limit = body.len().min(request.reply_limit() as usize);
    let line = body[..limit].split_inclusive(|b| *b == b'\n').next();
    let line = line.filter(|line| line.ends_with(b"\n"));
    let parsed = line.and_then(|line| serde_json::from_slice::<Response>(line).ok());
    let Some(response) = parsed else {
        assert!(matches!(reply, Err(Unreachable::NoAnswer)));
        return;
    };
    let again = serde_json::to_vec(&response).unwrap();
    assert_eq!(
        serde_json::from_slice::<Response>(&again).unwrap(),
        response
    );
    let (read_only, reason) = (response.read_only, response.reason);
    let native = response.native.clone();
    // Only a command that failed says something.
    let talks = native.is_some() && reason.is_none();
    match (reply, request.evidence(response).filter(|_| !talks)) {
        (Ok(reply), Some(evidence)) => {
            assert_eq!((reply.read_only, reply.result.err()), (read_only, reason));
            assert!(
                reads || !read_only || reason.is_some(),
                "a read-only helper wrote"
            );
            assert_eq!((reply.evidence, reply.native), (evidence, native));
        }
        (Err(Unreachable::NoAnswer), None) => {}
        _ => panic!("the socket decides otherwise"),
    }
}

/// What `serve` makes of a helper that answers with `body`.
async fn believed<T: Operation>(
    request: &T,
    body: &[u8],
) -> Result<zino_helper::Reply<T::Evidence>, Unreachable> {
    // An abstract name leaves no file behind.
    let name = format!("zino-fuzz-{}", std::process::id());
    let address = net::SocketAddr::from_abstract_name(&name).unwrap();
    let listener = net::UnixListener::bind_addr(&address).unwrap();
    listener.set_nonblocking(true).unwrap();
    let listener = UnixListener::from_std(listener).unwrap();
    let helper = async {
        let mut stream = BufReader::new(listener.accept().await.unwrap().0);
        stream.read_until(b'\n', &mut Vec::new()).await.unwrap();
        // `serve` hangs up as soon as it has seen enough.
        let _ = stream.write_all(body).await;
    };
    let socket = PathBuf::from(format!("\0{name}"));
    tokio::join!(helper, call(&socket, request)).1
}
