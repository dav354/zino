//! `serve` and its helper over an invented NAS, for browser tests only.
//!
//! Usage: `nas PORT [drives|missing|service]`: with pools of many disks, with the same pools
//! missing, or with the sign-in of the installed service. The account is `alice`, there `ada` or `vera`, who may only look. The
//! password is `correct`. Nothing here is installed.

use zino_system::accounts::Account;
use zino_system::pam::{LoginError, Password};
use zino_web::web::Verifier;

// The tests use more of it.
#[allow(dead_code)]
#[path = "../tests/common/exports.rs"]
mod exports;
#[allow(dead_code)]
#[path = "../tests/common/module.rs"]
mod module;
// Only the tests cause trouble on it.
#[allow(dead_code)]
#[path = "../tests/common/nas/mod.rs"]
mod nas;
#[path = "../tests/common/people.rs"]
mod people;
#[allow(dead_code)]
#[path = "../tests/common/samba.rs"]
mod samba;
#[allow(dead_code, reason = "Only the socket tests break them.")]
#[path = "../tests/common/selftests.rs"]
mod selftests;
#[allow(dead_code, reason = "Only the socket tests change them.")]
#[path = "../tests/common/snapshots.rs"]
mod snapshots;
#[allow(dead_code, reason = "Only the socket tests change them.")]
#[path = "../tests/common/timers.rs"]
mod timers;

struct Known;

impl Verifier for Known {
    fn verify(&self, _: &Account, password: Password) -> Result<(), LoginError> {
        match password.as_bytes() {
            b"correct" => Ok(()),
            _ => Err(LoginError::Denied(7)),
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let port: u16 = args
        .next()
        .ok_or("usage: nas PORT [drives|missing|service]")?
        .parse()?;
    let kind = args.next();
    let nas = std::sync::Arc::new(match kind.as_deref() {
        Some("drives") => nas::Nas::with_drives(),
        Some("missing") => nas::Nas::with_lost_drives(),
        _ => nas::Nas::default(),
    });
    let dir = std::env::temp_dir().join(format!("zino-nas-{}", std::process::id()));
    let router = match kind.as_deref() {
        Some("service") => nas::open_service(nas, Known, &dir, port).await,
        _ => nas::open_with(nas, Known, &dir, port).await,
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("Listen     http://127.0.0.1:{port}");
    tokio::select! {
        () = zino_web::server::serve(listener, router, std::future::pending()) => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
