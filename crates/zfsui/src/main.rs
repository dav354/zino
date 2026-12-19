//! Foreground explorer or isolated demo, selected before the listener starts.

use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU16;
use std::process::ExitCode;

use axum::Router;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use zfsui::host::OpenZfs;
use zfsui::pam::{AccountError, invoking_account, unprivileged_uid};
use zfsui::web::{App, Pam, demo_router, router};

const USAGE: &str = "\
Usage: zfsui serve [--read-only] [--port PORT]
       zfsui demo [--port PORT]

Both modes are read-only and listen on 127.0.0.1 (default port 8080).
Serve requires the Linux password of the account running zfsui.
Demo shows synthetic data without signing in or querying storage.";

#[derive(Debug, PartialEq, Eq)]
enum Mode {
    Serve,
    Demo,
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    mode: Mode,
    port: NonZeroU16,
}

impl Options {
    fn parse<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<Self, &'static str> {
        let mode = match args.next() {
            Some("serve") => Mode::Serve,
            Some("demo") => Mode::Demo,
            _ => return Err("Expected serve or demo."),
        };
        let mut port = None;
        let mut read_only = false;
        while let Some(option) = args.next() {
            match option {
                "--read-only" if mode == Mode::Serve && !read_only => read_only = true,
                "--port" if port.is_none() => {
                    port = Some(
                        args.next()
                            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
                            .and_then(|s| s.parse().ok())
                            .ok_or("--port needs a number from 1 to 65535.")?,
                    );
                }
                _ => return Err("Unknown or repeated option."),
            }
        }
        Ok(Self {
            mode,
            port: port.unwrap_or(NonZeroU16::new(8080).unwrap()),
        })
    }

    fn app(&self) -> Result<(Router, String), AccountError> {
        let port = self.port.get();
        match self.mode {
            Mode::Serve => {
                let account = invoking_account()?;
                let login = format!("{} via PAM (service login)", account.name);
                Ok((router(App::new(OpenZfs, Pam, account, port)), login))
            }
            Mode::Demo => {
                unprivileged_uid()?;
                Ok((demo_router(port), "none".into()))
            }
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let options = match Options::parse(args.iter().map(|arg| arg.to_str().unwrap_or(""))) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let (app, login) = match options.app() {
        Ok(app) => app,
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
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, options.port.get()));
        let listener = match TcpListener::bind(address).await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("zfsui: cannot listen on {address}: {error}");
                return ExitCode::FAILURE;
            }
        };
        let mode = match options.mode {
            Mode::Serve => "foreground",
            Mode::Demo => "demo · synthetic pools · no host access",
        };
        println!("Mode       {mode} · read-only");
        println!("Listen     http://{address}");
        println!("Login      {login}");
        println!("Install    none");
        // An SSE response can outlive every finite HTTP request.
        let (shutdown, signal) = tokio::sync::oneshot::channel();
        let server = axum::serve(listener, app).with_graceful_shutdown(async {
            let _ = signal.await;
        });
        let mut serving = std::pin::pin!(std::future::IntoFuture::into_future(server));
        let result = tokio::select! {
            result = &mut serving => result,
            () = stop() => {
                let _ = shutdown.send(());
                match tokio::time::timeout(std::time::Duration::from_secs(2), serving).await {
                    Ok(result) => result,
                    Err(_) => return ExitCode::SUCCESS,
                }
            }
        };
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("zfsui: server error: {error}");
                ExitCode::FAILURE
            }
        }
    })
}

/// Stop on Ctrl-C or SIGTERM; sessions end with the process.
async fn stop() {
    let mut term = signal(SignalKind::terminate()).ok();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = async { match term.as_mut() { Some(term) => { term.recv().await; } None => std::future::pending().await } } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_and_port_are_selected_only_at_startup() {
        let serve = Options::parse(["serve"].into_iter()).unwrap();
        assert_eq!(serve.mode, Mode::Serve);
        assert_eq!(serve.port.get(), 8080);
        assert_eq!(
            Options::parse(["serve", "--read-only"].into_iter()),
            Ok(serve)
        );
        let demo = Options::parse(["demo", "--port", "65535"].into_iter()).unwrap();
        assert_eq!(demo.mode, Mode::Demo);
        assert_eq!(demo.port.get(), 65535);
    }

    #[test]
    fn invalid_options_never_fall_back_to_another_mode_or_port() {
        for args in [
            "",
            "live",
            "serve demo",
            "demo --live",
            "demo --read-only",
            "serve --read-only --read-only",
            "serve --port",
            "demo --port 0",
            "serve --port 65536",
            "demo --port +80",
            "demo --port 80 --port 81",
            "serve --listen 0.0.0.0",
            "serve --config file",
        ] {
            assert!(Options::parse(args.split_whitespace()).is_err(), "{args}");
        }
    }
}
