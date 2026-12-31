//! The service or a run in the foreground, their helper and local commands.

mod auth;
mod helper;
mod options;

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::runtime::{Builder, Runtime};
use tokio::signal::unix::{SignalKind, signal};
use zino::cli;
use zino::support::{self, Installed};
use zino_core::config::HOST_FILE;
use zino_helper::socket_path;
use zino_system::accounts::{AccountError, invoking_entry, unprivileged_uid};
use zino_system::host::OpenZfs;
use zino_web::server;
use zino_web::socket::{self, Private};
use zino_web::web::{App, Pam, router};

use options::{Command, USAGE};

const OR_PORT: &str = "`serve --port 8080` listens on 127.0.0.1 instead, where every account of this host can connect";
const RISK: &str =
    "other accounts of this host can connect, and take the port while Zino is stopped";

enum Listener {
    /// With its address, and whether somebody else could take it while Zino is stopped.
    Port(TcpListener, SocketAddr, bool),
    Socket(Private),
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let args: Vec<_> = args.iter().map(|arg| arg.to_str().unwrap_or("")).collect();
    let options = match Command::parse(&args) {
        Ok(Command::Serve(options)) => options,
        Ok(Command::Helper(options)) => return helper::run(&options),
        Ok(Command::Version) => {
            println!("zino {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Command::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(command) => return local(command),
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    // Exit code 2 keeps systemd from trying again.
    // SAFETY: the only call, before the runtime or anything else opens a file.
    let passed = match unsafe { server::passed() } {
        Ok(Some(_)) if options.port.is_some() => {
            eprintln!("zino: systemd passes the socket, so --port has no effect. Remove it.");
            return ExitCode::from(2);
        }
        Ok(passed) => passed,
        Err(error) => {
            eprintln!("zino: cannot use the socket from systemd: {error}.");
            return ExitCode::from(2);
        }
    };
    zino_system::host::keep_out_of_core_dumps();
    let entry = match invoking_entry() {
        Ok(entry) => entry,
        Err(AccountError::Root) => {
            eprintln!("zino: refusing to run as root. Start it as an unprivileged account.");
            return ExitCode::FAILURE;
        }
        Err(AccountError::Unresolved) => {
            eprintln!("zino: cannot resolve the account for this user ID.");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let code = runtime.block_on(async {
        let service = entry.is_service();
        let (account, home) = (entry.account, entry.home);
        let listener = match (passed, options.port) {
            (Some(listener), _) => on_port(TcpListener::from_std(listener), false)
                .map_err(|error| format!("cannot use the socket from systemd: {error}")),
            (None, Some(port)) => on_port(
                TcpListener::bind((Ipv4Addr::LOCALHOST, port.get())).await,
                true,
            )
            .map_err(|error| format!("cannot listen on 127.0.0.1:{port}: {error}")),
            (None, None) => socket::bind(&socket::runtime_directory(account.uid), account.uid)
                .map(Listener::Socket)
                .map_err(|error| format!("{error}.\nzino: {OR_PORT}")),
        };
        let listener = match listener {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("zino: {error}.");
                // Its unit may not open one itself.
                if service {
                    eprintln!("zino: `systemctl status zino.socket` says why systemd passed none.");
                }
                return ExitCode::FAILURE;
            }
        };
        let access = if options.read_only {
            "read-only"
        } else if service {
            "changes through zino-helper.service"
        } else {
            "changes through `sudo zino helper`"
        };
        let mode = if service { "service" } else { "foreground" };
        println!("Mode       {mode} · {access}");
        let port = match &listener {
            Listener::Port(_, address, open) => {
                println!("Listen     http://{address}");
                if *open {
                    println!("Risk       {RISK}");
                }
                Some(address.port())
            }
            Listener::Socket(private) => {
                let (path, name) = (private.path().display(), &account.name);
                let host = zino_system::host::name().unwrap_or_else(|| "HOST".into());
                println!("Listen     {path}");
                println!("Connect    ssh -L 8080:{path} {name}@{host}");
                println!("Open       http://localhost:8080");
                None
            }
        };
        let sign_ins = service.then(auth::sign_ins);
        if let Some((_, ways)) = &sign_ins {
            println!("Login      {ways}");
        } else {
            println!("Login      {} via PAM (service login)", account.name);
            println!("Install    none");
        }
        let socket = socket_path(account.uid);
        let app = App::new(OpenZfs, Pam, account, port);
        if let Some(origin) = options.origin {
            app.accept_origin(origin);
        }
        if let Some((sign_ins, _)) = sign_ins {
            app.sign_in_through(socket.clone());
            app.sign_in_as(sign_ins);
        }
        // systemd names the directory; a run in a terminal writes no files (ADR 0037).
        let state = std::env::var_os("STATE_DIRECTORY").map(PathBuf::from);
        let people = state.as_ref().map(|state| state.join("people"));
        // The service has no home of a person, so its helper opens them.
        app.configure(HOST_FILE.into(), (!service).then_some(home), people);
        let history = state
            .as_ref()
            .map(|state| Arc::new(state.join("history.json")));
        if let Some(file) = history.clone() {
            let metrics = app.metrics().clone();
            metrics.restore(&file);
            tokio::spawn(async move { metrics.save_regularly(&file).await });
        }
        if let Some(state) = state {
            app.recall(state.join("seen.json"));
        }
        tokio::spawn(app.clone().remember());
        // Writes go only through the helper; --read-only asks it for sign-ins at most.
        if !options.read_only {
            app.enable_writes(socket);
            tokio::spawn(app.clone().follow());
        }
        tokio::spawn(app.clone().measure());
        let router = router(app.clone());
        match listener {
            Listener::Port(listener, ..) => server::serve(listener, router, stop()).await,
            Listener::Socket(private) => server::serve(private, router, stop()).await,
        }
        if let Some(file) = history {
            app.metrics().save(&file).await;
        }
        app.keep().await;
        ExitCode::SUCCESS
    });
    // A PAM module may still hang in its own thread.
    runtime.shutdown_background();
    code
}

fn on_port(listener: std::io::Result<TcpListener>, open: bool) -> std::io::Result<Listener> {
    let listener = listener?;
    let address = listener.local_addr()?;
    Ok(Listener::Port(listener, address, open))
}

fn runtime() -> Result<Runtime, ExitCode> {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| {
            eprintln!("zino: cannot start the runtime: {error}");
            ExitCode::FAILURE
        })
}

/// Run a local command as the caller. Root is refused before any query.
fn local(command: Command) -> ExitCode {
    if unprivileged_uid().is_err() {
        match command {
            // On some hosts root is the only person, and the account of the service may read the log.
            Command::Support(_) => eprintln!(
                "zino: refusing to run as root. Use the account of the service: runuser -u zino -- zino support"
            ),
            _ => {
                eprintln!("zino: refusing to run as root. Start it as an unprivileged account.");
            }
        }
        return ExitCode::FAILURE;
    }
    if let Command::AuthTest(file) = &command {
        return auth::test(file);
    }
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    let (mut out, mut err) = (std::io::stdout().lock(), std::io::stderr());
    let result = runtime.block_on(async {
        match command {
            Command::Status => cli::status(&OpenZfs, &mut out, &mut err).await,
            Command::Tasks => cli::tasks(&OpenZfs, &mut out, &mut err).await,
            Command::Follow => cli::follow(&OpenZfs, &mut out, &mut err, stop()).await,
            Command::Support(contents) => {
                support::support(
                    OpenZfs,
                    &Installed::read(USAGE),
                    contents,
                    &mut out,
                    &mut err,
                )
                .await
            }
            Command::Plan(plan) => cli::plan(&OpenZfs, &plan, &mut out, &mut err).await,
            Command::Serve(_)
            | Command::Helper(_)
            | Command::AuthTest(_)
            | Command::Version
            | Command::Help => {
                unreachable!("main handles these itself")
            }
        }
    });
    match result.and_then(|code| out.flush().map(|()| code)) {
        Ok(code) => ExitCode::from(code),
        // A closed pipe, e.g. `| head`, is a normal way to stop reading.
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(err, "zino: cannot write output: {error}");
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
