//! `serve` and its helper over an invented NAS, for browser tests only.
//!
//! Usage: `nas PORT [drives|missing|providers|service [LAB]]`: with pools of many disks, with the
//! same pools missing, or with the sign-in of the installed service. In LAB, `config.toml`,
//! `credentials/` and `curl` let people of a provider in; `providers` has only some that never
//! answer. The account is `alice`, there `ada` or `vera`, who may only look. The
//! password is `correct`. Nothing here is installed.

use std::path::Path;

use zino_core::config::sign_in::SignIn;
use zino_system::accounts::Account;
use zino_system::pam::{LoginError, Password};
use zino_web::oidc::{Curl, SignIns};
use zino_web::web::{App, Verifier};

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

/// The way in through the providers of the lab, after the same test as `zino auth test`.
async fn lab(directory: &Path) -> std::io::Result<SignIns> {
    let settings = SignIn::read(&std::fs::read_to_string(directory.join("config.toml"))?);
    assert_eq!(settings.problems, [], "the settings of the lab");
    let providers = settings.providers.iter();
    let names: Vec<_> = providers.map(|one| one.name.clone()).collect();
    let curl = Curl(directory.join("curl"));
    let sign_ins = SignIns::new(settings, curl, Some(directory.join("credentials")));
    for name in names {
        for (what, result) in sign_ins.test(&name).await {
            println!("test {what}: {result:?}");
        }
    }
    Ok(sign_ins)
}

/// Two providers that never answer.
fn silent() -> SignIns {
    let provider = |name: &str, label: &str| {
        format!(
            "[oidc.{name}]\nname = \"{label}\"\nissuer = \"https://127.0.0.1:9\"\n\
             client_id = \"zino\"\nclient_secret = \"credential:oidc\"\n\
             administrators = [\"admins\"]\n"
        )
    };
    let (home, work) = (
        provider("home", "Home"),
        provider("work", "Company directory"),
    );
    let text = format!("[sign_in]\nlinux_accounts = false\n{home}{work}");
    SignIns::new(SignIn::read(&text), Curl("/nonexistent".into()), None)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let port: u16 = args
        .next()
        .ok_or("usage: nas PORT [drives|missing|providers|service [LAB]]")?
        .parse()?;
    let kind = args.next();
    let sign_ins = match (kind.as_deref(), args.next()) {
        (Some("providers"), _) => Some(silent()),
        (_, Some(directory)) => Some(lab(Path::new(&directory)).await?),
        _ => None,
    };
    let nas = std::sync::Arc::new(match kind.as_deref() {
        Some("drives") => nas::Nas::with_drives(),
        Some("missing") => nas::Nas::with_lost_drives(),
        _ => nas::Nas::default(),
    });
    let dir = std::env::temp_dir().join(format!("zino-nas-{}", std::process::id()));
    let router = match kind.as_deref() {
        Some("service" | "providers") => {
            let prepare = |app: &App<_, _>| {
                if let Some(sign_ins) = sign_ins {
                    app.sign_in_as(sign_ins);
                }
            };
            nas::open_service(nas, Known, &dir, port, prepare).await
        }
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
