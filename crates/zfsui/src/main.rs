//! Foreground explorer or isolated demo, selected before the listener starts.

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU16;
use std::process::ExitCode;

use axum::Router;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use zfsui::cli;
use zfsui::host::OpenZfs;
use zfsui::pam::{AccountError, invoking_account, unprivileged_uid};
use zfsui::web::{App, Pam, demo_router, router};

const USAGE: &str = "\
Usage: zfsui serve [--read-only] [--port PORT]
       zfsui demo [--port PORT]
       zfsui status
       zfsui tasks [follow]

serve and demo are read-only and listen on 127.0.0.1 (default port 8080).
Serve requires the Linux password of the account running zfsui.
Demo shows synthetic data without signing in or querying storage.
status and tasks read the host as the calling user, without a listener.";

#[derive(Debug, PartialEq, Eq)]
enum Mode {
    Serve,
    Demo,
}

/// Local commands never take listener options (ADR 0019).
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Listen(Options),
    Status,
    Tasks,
    Follow,
}

impl Command {
    fn parse(args: &[&str]) -> Result<Self, &'static str> {
        match args {
            ["status"] => Ok(Self::Status),
            ["tasks"] => Ok(Self::Tasks),
            ["tasks", "follow"] => Ok(Self::Follow),
            ["status" | "tasks", ..] => Err("status, tasks and tasks follow take no options."),
            _ => Options::parse(args.iter().copied()).map(Self::Listen),
        }
    }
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
            _ => return Err("Expected serve, demo, status or tasks."),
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
    let args: Vec<_> = args.iter().map(|arg| arg.to_str().unwrap_or("")).collect();
    let options = match Command::parse(&args) {
        Ok(Command::Listen(options)) => options,
        Ok(command) => return local(command),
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

/// Run a local command as the caller. Root is refused before any query.
fn local(command: Command) -> ExitCode {
    if unprivileged_uid().is_err() {
        eprintln!("zfsui: refusing to run as root. Start it as an unprivileged account.");
        return ExitCode::FAILURE;
    }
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
    let (mut out, mut err) = (std::io::stdout().lock(), std::io::stderr());
    let result = runtime.block_on(async {
        match command {
            Command::Status => cli::status(&OpenZfs, &mut out, &mut err).await,
            Command::Tasks => cli::tasks(&OpenZfs, &mut out, &mut err).await,
            Command::Follow => cli::follow(&OpenZfs, &mut out, &mut err, stop()).await,
            Command::Listen(_) => unreachable!("listener modes start in main"),
        }
    });
    match result.and_then(|code| out.flush().map(|()| code)) {
        Ok(code) => ExitCode::from(code),
        // A closed pipe, e.g. `| head`, is a normal way to stop reading.
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(err, "zfsui: cannot write output: {error}");
            ExitCode::FAILURE
        }
    }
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
            "status --read-only",
            "status --port 8080",
            "tasks --port 8080",
            "tasks follow extra",
            "tasks watch",
            "follow",
        ] {
            let args: Vec<_> = args.split_whitespace().collect();
            assert!(Command::parse(&args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn local_commands_are_distinct_from_listeners() {
        assert_eq!(Command::parse(&["status"]), Ok(Command::Status));
        assert_eq!(Command::parse(&["tasks"]), Ok(Command::Tasks));
        assert_eq!(Command::parse(&["tasks", "follow"]), Ok(Command::Follow));
        assert!(matches!(
            Command::parse(&["demo", "--port", "18082"]),
            Ok(Command::Listen(Options {
                mode: Mode::Demo,
                ..
            }))
        ));
    }
}
