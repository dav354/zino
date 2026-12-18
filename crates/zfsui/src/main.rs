//! `zfsui serve`: the foreground, read-only explorer.

use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;

use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use zfsui::host::OpenZfs;
use zfsui::pam::{AccountError, invoking_account};
use zfsui::web::{App, Pam, router};

const USAGE: &str = "\
Usage: zfsui serve [--read-only] [--port PORT]

Run the read-only explorer in the foreground on 127.0.0.1.
Sign in with the Linux password of the account running zfsui.
Writes are never possible; --read-only is accepted for clarity.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port = match parse(&args) {
        Ok(port) => port,
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let account = match invoking_account() {
        Ok(account) => account,
        Err(AccountError::Root) => {
            eprintln!("zfsui: refusing to run as root. Start it as an unprivileged account.");
            return ExitCode::FAILURE;
        }
        Err(AccountError::Unresolved) => {
            eprintln!("zfsui: cannot resolve the account for this user ID.");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("zfsui: cannot start the runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let listener = match TcpListener::bind(address).await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("zfsui: cannot listen on {address}: {error}");
                return ExitCode::FAILURE;
            }
        };
        println!("Mode       foreground · read-only");
        println!("Listen     http://{address}");
        println!("Login      {} via PAM (service login)", account.name);
        println!("Install    none");
        let app = router(App::new(OpenZfs, Pam, account, port));
        match axum::serve(listener, app)
            .with_graceful_shutdown(stop())
            .await
        {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("zfsui: server error: {error}");
                ExitCode::FAILURE
            }
        }
    })
}

fn parse(args: &[String]) -> Result<u16, String> {
    let Some((command, options)) = args.split_first() else {
        return Err("Missing command.".into());
    };
    if command != "serve" {
        return Err(format!("Unknown command: {command}"));
    }
    let mut port = 8080;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        match option.as_str() {
            "--read-only" => {}
            "--port" => {
                port = options
                    .next()
                    .and_then(|p| p.parse().ok())
                    .filter(|&p| p != 0)
                    .ok_or("--port needs a number from 1 to 65535.")?;
            }
            other => return Err(format!("Unknown option: {other}")),
        }
    }
    Ok(port)
}

/// Stop on Ctrl-C or SIGTERM; sessions end with the process.
async fn stop() {
    let mut term = signal(SignalKind::terminate()).ok();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = async { match term.as_mut() { Some(term) => { term.recv().await; } None => std::future::pending().await } } => {}
    }
}
