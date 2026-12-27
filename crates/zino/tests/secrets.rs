//! A passphrase on its way to OpenZFS leaves no copy in freed memory (ADR 0026).
//!
//! Every block this test process releases passes through [`Watching`], so this
//! needs a test binary of its own.

// Only a part is used here; `suite` compiles it without this.
#[allow(dead_code)]
mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::helper::{
    ENCRYPTED, Fake, Scratch, Step, key_query, key_reading, key_request, media, own_uid, set_source,
};
use zino_core::reason::Reason;
use zino_helper::{self as helper, DatasetOp, DatasetRequest, Grants, Listen, SignInRequest};

const PASSPHRASE: &[u8] = b"fixture-not-a-real-key";
/// The same bytes as they cross the socket.
const HEX: &[u8] = b"666978747572652d6e6f742d612d7265616c2d6b6579";

/// Freed blocks that still held the passphrase.
static LEFT: AtomicUsize = AtomicUsize::new(0);

struct Watching;

// SAFETY: every call goes to the system allocator with the same arguments.
unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // Zeroed, so that all of a block may be read when it is released.
        // SAFETY: the caller keeps the contract of `GlobalAlloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the block is live until the call below and was initialized above.
        let bytes = unsafe { std::slice::from_raw_parts(block, layout.size()) };
        let holds = |secret: &[u8]| bytes.windows(secret.len()).any(|w| w == secret);
        if holds(PASSPHRASE) || holds(HEX) {
            LEFT.fetch_add(1, Ordering::SeqCst);
        }
        // SAFETY: the block comes from `System` with this layout.
        unsafe { System.dealloc(block, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Watching = Watching;

/// Only one test counts at a time.
async fn counting() -> tokio::sync::MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let turn = ONE_AT_A_TIME.lock().await;
    for copy in [PASSPHRASE, HEX] {
        drop(std::hint::black_box(copy.to_vec()));
        assert_eq!(LEFT.swap(0, Ordering::SeqCst), 1, "a forgotten copy counts");
    }
    turn
}

/// Load a key with this passphrase and count the copies left in freed memory.
async fn left_behind(passphrase: &str) -> usize {
    let _counting = counting().await;

    let root = Fake::inventory(&["idle"]);
    let mut doc = key_reading(&root, "prompt", "off");
    let reading = |doc: &serde_json::Value| common::ok(&serde_json::to_vec(doc).unwrap());
    root.set(key_query(), reading(&doc));
    let mut request: DatasetRequest = serde_json::from_value(key_request(&doc, "load")).unwrap();
    let DatasetOp::Key(key) = &mut request.op else {
        panic!("a key request")
    };
    key.passphrase = Some(serde_json::from_value(passphrase.into()).unwrap());
    set_source(&mut doc, ENCRYPTED, "keystatus", "available", "NONE", "-");
    root.steps.lock().unwrap().push_back(Step {
        ok: true,
        readings: vec![(key_query(), reading(&doc))],
        meanwhile: None,
    });

    let scratch = Scratch::new();
    let listen = Listen {
        grants: Grants::dataset(media()),
        ..scratch.listen(own_uid())
    };
    let listener = helper::bind(&listen).unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let stopped = async {
        let _ = stopped.await;
    };
    let client = async {
        let reply = helper::call(&listen.socket, &request).await.unwrap();
        stop.send(()).unwrap();
        reply
    };
    let (reply, ()) = tokio::join!(
        client,
        helper::serve(&root, &listen, listener, stopped, |_| ())
    );
    assert_eq!(reply.result, Ok(()));
    let received = std::mem::take(&mut *root.secrets.lock().unwrap());
    let DatasetOp::Key(key) = &request.op else {
        unreachable!()
    };
    assert!(received == [key.passphrase.clone()]);
    drop((received, request));
    LEFT.swap(0, Ordering::SeqCst)
}

#[tokio::test]
async fn no_side_of_the_socket_releases_a_readable_passphrase() {
    assert_eq!(left_behind("fixture-not-a-real-key").await, 0);
}

#[tokio::test]
async fn a_passphrase_with_escaped_characters_leaves_no_copy_either() {
    assert_eq!(left_behind(r#"fixture-not-a-real-key"\"#).await, 0);
}

#[tokio::test]
async fn a_password_for_signing_in_leaves_no_copy() {
    let _counting = counting().await;
    let root = Fake::inventory(&["idle"]);
    let scratch = Scratch::new();
    let listen = Listen {
        sign_in: true,
        ..scratch.listen(own_uid())
    };
    let listener = helper::bind(&listen).unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let password = String::from_utf8(PASSPHRASE.to_vec()).unwrap();
    let request = SignInRequest::new("ada".into(), password.into());
    let client = async {
        let reply = helper::call(&listen.socket, &request).await.unwrap();
        stop.send(()).unwrap();
        reply
    };
    let stopped = async {
        let _ = stopped.await;
    };
    let (reply, ()) = tokio::join!(
        client,
        helper::serve(&root, &listen, listener, stopped, |_| ())
    );
    assert_eq!(reply.result, Err(Reason::SignInRefused));
    assert_eq!(*root.verified.lock().unwrap(), ["ada"]);
    drop(request);
    assert_eq!(LEFT.swap(0, Ordering::SeqCst), 0);
}
