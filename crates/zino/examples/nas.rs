//! `serve` and its helper over an invented NAS, for browser tests only.
//!
//! Usage: `nas PORT`. The password is `correct`. Nothing here is installed.

use zino_web::pam::{Account, LoginError, Password};
use zino_web::web::Verifier;

// Only the tests cause trouble on it.
#[allow(dead_code)]
#[path = "../tests/common/nas/mod.rs"]
mod nas;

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
    let port: u16 = std::env::args().nth(1).ok_or("usage: nas PORT")?.parse()?;
    let dir = std::env::temp_dir().join(format!("zino-nas-{}", std::process::id()));
    let router = nas::open(Known, &dir, port).await;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("Listen     http://127.0.0.1:{port}");
    tokio::select! {
        () = zino_web::server::serve(listener, router, std::future::pending()) => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
