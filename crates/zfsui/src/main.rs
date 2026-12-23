//! Foreground explorer or isolated demo, selected before the listener starts.

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU16;
use std::process::ExitCode;

use axum::Router;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use zfsui::host::OpenZfs;
use zfsui::pam::{AccountError, invoking_account, unprivileged_uid};
use zfsui::web::{App, Pam, demo_router, router};
use zfsui::{cli, helper};

const USAGE: &str = "\
Usage: zfsui serve [--read-only] [--port PORT]
       zfsui demo [--port PORT]
       zfsui status
       zfsui tasks [follow]
       zfsui plan scrub start|pause|stop POOL
       zfsui plan trim start|suspend|cancel POOL
       zfsui plan snapshot DATASET@NAME [--recursive]
       zfsui plan set DATASET PROPERTY=VALUE
       zfsui plan inherit DATASET PROPERTY
       sudo zfsui helper [--read-only | --datasets DATASET]

serve and demo listen on 127.0.0.1 (default port 8080).
serve requires the Linux password of the account running zfsui.
Use serve --read-only to disable scrub and TRIM controls.
demo shows synthetic data without signing in or querying storage.
status, tasks and plan read the host as the calling user, without a listener.
plan previews a change like the browser and never applies it.
helper runs scrub and TRIM requests from your own serve as root; start it with sudo.
--datasets also allows dataset and snapshot changes, including destruction and rollback, under DATASET.";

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
    Plan(cli::Plan),
    Helper {
        read_only: bool,
        datasets: Option<String>,
    },
}

impl Command {
    fn parse(args: &[&str]) -> Result<Self, &'static str> {
        match args {
            ["status"] => Ok(Self::Status),
            ["tasks"] => Ok(Self::Tasks),
            ["tasks", "follow"] => Ok(Self::Follow),
            ["status" | "tasks", ..] => Err("status, tasks and tasks follow take no options."),
            ["plan", rest @ ..] => cli::Plan::parse(rest).map(Self::Plan),
            ["helper"] => Ok(Self::Helper {
                read_only: false,
                datasets: None,
            }),
            ["helper", "--read-only"] => Ok(Self::Helper {
                read_only: true,
                datasets: None,
            }),
            ["helper", "--datasets", name] if !name.is_empty() && !name.starts_with('-') => {
                Ok(Self::Helper {
                    read_only: false,
                    datasets: Some((*name).to_owned()),
                })
            }
            ["helper", ..] => Err("helper takes either --read-only or --datasets DATASET."),
            _ => Options::parse(args.iter().copied()).map(Self::Listen),
        }
    }
}

/// What one mode serves, and the work that runs next to it.
struct Site {
    router: Router,
    login: String,
    background: Option<futures_util::future::BoxFuture<'static, ()>>,
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    mode: Mode,
    port: NonZeroU16,
    read_only: bool,
}

impl Options {
    fn parse<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<Self, &'static str> {
        let mode = match args.next() {
            Some("serve") => Mode::Serve,
            Some("demo") => Mode::Demo,
            _ => return Err("Expected serve, demo, status, tasks or helper."),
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
            read_only,
        })
    }

    fn app(&self) -> Result<Site, AccountError> {
        let port = self.port.get();
        match self.mode {
            Mode::Serve => {
                let account = invoking_account()?;
                let login = format!("{} via PAM (service login)", account.name);
                let socket = helper::socket_path(account.uid);
                let app = App::new(OpenZfs, Pam, account, port);
                // Writes go only through the helper; --read-only never contacts it.
                if !self.read_only {
                    app.enable_writes(socket);
                }
                Ok(Site {
                    background: Some(Box::pin(app.clone().measure())),
                    router: router(app),
                    login,
                })
            }
            Mode::Demo => {
                unprivileged_uid()?;
                Ok(Site {
                    router: demo_router(port),
                    login: "none".into(),
                    background: None,
                })
            }
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let args: Vec<_> = args.iter().map(|arg| arg.to_str().unwrap_or("")).collect();
    let options = match Command::parse(&args) {
        Ok(Command::Listen(options)) => options,
        Ok(Command::Helper {
            read_only,
            datasets,
        }) => return helper(read_only, datasets.as_deref()),
        Ok(command) => return local(command),
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let site = match options.app() {
        Ok(site) => site,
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
        let access = match options.mode {
            Mode::Serve if !options.read_only => "scrub and TRIM through `sudo zfsui helper`",
            Mode::Serve => "read-only",
            Mode::Demo => "simulated changes",
        };
        println!("Mode       {mode} · {access}");
        println!("Listen     http://{address}");
        println!("Login      {}", site.login);
        println!("Install    none");
        // An SSE response can outlive every finite HTTP request.
        let (shutdown, signal) = tokio::sync::oneshot::channel();
        if let Some(work) = site.background {
            tokio::spawn(work);
        }
        let server = axum::serve(listener, site.router).with_graceful_shutdown(async {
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
            Command::Plan(plan) => cli::plan(&OpenZfs, &plan, &mut out, &mut err).await,
            Command::Listen(_) | Command::Helper { .. } => {
                unreachable!("listener modes and the helper start in main")
            }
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

fn operator_uid(value: Option<&str>) -> Option<u32> {
    value?.parse().ok().filter(|&uid| uid != 0)
}

/// Serve scrub and TRIM requests for the account that ran sudo (ADR 0022),
/// plus dataset requests within an explicit subtree (ADR 0023).
fn helper(read_only: bool, datasets: Option<&str>) -> ExitCode {
    if !zfsui::pam::running_as_root() {
        eprintln!("zfsui: start the helper with sudo: sudo zfsui helper");
        return ExitCode::FAILURE;
    }
    // A full sudo rule lets the caller choose this; such a caller is root anyway.
    let Some(uid) = operator_uid(std::env::var("SUDO_UID").ok().as_deref()) else {
        eprintln!(
            "zfsui: the helper serves the account that ran sudo; SUDO_UID is missing or root."
        );
        return ExitCode::FAILURE;
    };
    let Ok(account) = zfsui::pam::account(uid) else {
        eprintln!("zfsui: cannot resolve the account for UID {uid}.");
        return ExitCode::FAILURE;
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
        // Resolve before binding, so a refused grant never serves anything.
        let grants = match datasets {
            None => helper::Grants::default(),
            Some(name) => match helper::resolve(&helper::System, name).await {
                Ok(grant) => helper::Grants::dataset(grant),
                Err(error) => {
                    let why = match error {
                        helper::GrantError::InvalidName => "is not a filesystem or volume name",
                        helper::GrantError::Missing => "is not an imported filesystem or volume",
                        helper::GrantError::Unreadable => "could not be read from native state",
                    };
                    eprintln!("zfsui: --datasets {name} {why}. Nothing is served.");
                    return ExitCode::FAILURE;
                }
            },
        };
        let listen = helper::Listen {
            socket: helper::socket_path(uid),
            operator: uid,
            directory_owner: 0,
            read_only,
            grants,
        };
        let listener = match helper::bind(&listen) {
            Ok(listener) => listener,
            Err(helper::StartError::AlreadyRunning) => {
                eprintln!("zfsui: a helper already serves {}.", account.name);
                return ExitCode::FAILURE;
            }
            Err(helper::StartError::UnsafeDirectory) => {
                eprintln!(
                    "zfsui: {} is not a directory owned by root and closed to others.",
                    helper::SOCKET_DIR
                );
                return ExitCode::FAILURE;
            }
            Err(helper::StartError::Io(error)) => {
                eprintln!("zfsui: cannot create {}: {error}", listen.socket.display());
                return ExitCode::FAILURE;
            }
        };
        let datasets = listen.grants.datasets();
        let mode = match (datasets, read_only) {
            (_, true) => "read-only, refuses every operation".to_owned(),
            ([], false) => "scrub and TRIM".to_owned(),
            (grants, false) => format!(
                "scrub and TRIM, datasets in {}",
                grants
                    .iter()
                    .map(|grant| grant.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        println!("Helper     serving {} (uid {uid}) · {mode}", account.name);
        for grant in datasets {
            println!(
                "Datasets   {} and descendants · dataset GUID {} · pool GUID {}",
                grant.name, grant.guid, grant.pool_guid
            );
        }
        println!("Socket     {}", listen.socket.display());
        println!("Stop       Ctrl-C");
        helper::serve(&helper::System, &listen, listener, stop(), |line| {
            eprintln!(
                "{} {line}",
                zfsui::format::rfc3339(std::time::SystemTime::now())
            );
        })
        .await;
        ExitCode::SUCCESS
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
    fn helper_requires_a_non_root_sudo_uid() {
        for uid in [None, Some(""), Some("0"), Some("-1"), Some("alice")] {
            assert_eq!(operator_uid(uid), None);
        }
        assert_eq!(operator_uid(Some("1001")), Some(1001));
    }

    #[test]
    fn mode_and_port_are_selected_only_at_startup() {
        let serve = Options::parse(["serve"].into_iter()).unwrap();
        assert_eq!(serve.mode, Mode::Serve);
        assert_eq!(serve.port.get(), 8080);
        assert!(!serve.read_only, "writes need the helper but are offered");
        let read_only = Options::parse(["serve", "--read-only"].into_iter()).unwrap();
        assert!(read_only.read_only);
        assert_eq!((read_only.mode, read_only.port), (serve.mode, serve.port));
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
            "helper --port 8080",
            "helper --read-only --read-only",
            "helper extra",
            "helper --datasets",
            "helper --datasets --read-only",
            "helper --datasets -h",
            "helper --read-only --datasets tank",
            "helper --datasets tank --read-only",
            "helper --datasets tank --datasets tank",
            "helper --datasets tank extra",
            "helper --datasets=tank",
            "serve --datasets tank",
            "demo --datasets tank",
            "status --datasets tank",
            "plan",
            "plan --port 8080",
            "plan scrub resume tank",
            "plan scrub start -h",
            "plan scrub start tank extra",
            "plan snapshot tank",
            "plan snapshot tank@",
            "plan snapshot -r@x",
            "plan snapshot tank@x -r",
            "plan set tank compression",
            "plan set tank dedup=on",
            "plan inherit tank/ compression",
            "plan destroy tank",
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
        assert_eq!(
            Command::parse(&["helper", "--read-only"]),
            Ok(Command::Helper {
                read_only: true,
                datasets: None
            })
        );
        assert_eq!(
            Command::parse(&["plan", "scrub", "pause", "tank"]),
            Ok(Command::Plan(cli::Plan::Maintenance(
                zfsui::maintenance::Op::ScrubPause,
                "tank".into()
            )))
        );
        assert!(matches!(
            Command::parse(&["plan", "set", "tank/media", "compression=gzip"]),
            Ok(Command::Plan(cli::Plan::Set { .. }))
        ));
        assert_eq!(
            Command::parse(&["helper", "--datasets", "tank/media"]),
            Ok(Command::Helper {
                read_only: false,
                datasets: Some("tank/media".into())
            })
        );
        assert!(matches!(
            Command::parse(&["demo", "--port", "18082"]),
            Ok(Command::Listen(Options {
                mode: Mode::Demo,
                ..
            }))
        ));
    }
}
