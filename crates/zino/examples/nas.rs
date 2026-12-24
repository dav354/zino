//! `serve` and its helper over an invented NAS, for browser tests only.
//!
//! Usage: `nas PORT [drives]`, with pools of many disks if asked. The account is `alice`, the
//! password `correct`. Nothing here is installed.

use zino_web::pam::{Account, LoginError, Password};
use zino_web::web::Verifier;

// The tests use more of it.
#[allow(dead_code)]
#[path = "../tests/common/exports.rs"]
mod exports;
// Only the tests cause trouble on it.
#[allow(dead_code)]
#[path = "../tests/common/nas/mod.rs"]
mod nas;
#[path = "../tests/common/people.rs"]
mod people;
#[allow(dead_code)]
#[path = "../tests/common/samba.rs"]
mod samba;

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
    let port: u16 = args.next().ok_or("usage: nas PORT [drives]")?.parse()?;
    let nas = match args.next().as_deref() {
        Some("drives") => nas::Nas::with_drives(),
        _ => nas::Nas::default(),
    };
    let dir = std::env::temp_dir().join(format!("zino-nas-{}", std::process::id()));
    let router = nas::open_with(std::sync::Arc::new(nas), Known, &dir, port).await;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("Listen     http://127.0.0.1:{port}");
    tokio::select! {
        () = zino_web::server::serve(listener, router, std::future::pending()) => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
