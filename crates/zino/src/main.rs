//! Foreground explorer, helper and local commands.

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU16;
use std::process::ExitCode;

use tokio::net::TcpListener;
use tokio::runtime::{Builder, Runtime};
use tokio::signal::unix::{SignalKind, signal};
use zino::cli;
use zino_helper as helper;
use zino_system::host::OpenZfs;
use zino_web::pam::{AccountError, invoking_account, unprivileged_uid};
use zino_web::server;
use zino_web::web::{App, Pam, router};

const USAGE: &str = "\
Usage: zino serve [--read-only] [--port PORT]
       zino status
       zino tasks [follow]
       zino plan scrub start|errors|pause|stop POOL
       zino plan trim start|suspend|cancel POOL
       zino plan snapshot DATASET@NAME [--recursive]
       zino plan set DATASET PROPERTY=VALUE
       zino plan inherit DATASET PROPERTY
       sudo zino helper [--read-only | --datasets DATASET [--shares [--smb-users] [--accounts]]]
       zino --version

serve listens on 127.0.0.1 (default port 8080).
serve requires the Linux password of the account running Zino.
Use serve --read-only to refuse every change.
status, tasks and plan read the host as the calling user, without a listener.
plan previews a change like the browser and never applies it.
helper carries out changes from your own serve as root; start it with sudo.
Without --datasets it allows only scrub and TRIM.
--datasets also allows dataset and snapshot changes, including destruction and rollback, under DATASET.
--shares also allows sharing them over the network and changing who owns their top directories.
--smb-users also allows changing which accounts can sign in over SMB and their SMB passwords.
--accounts also allows creating Linux accounts without a login and groups, and changing members.";

/// Local commands never take listener options (ADR 0019).
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Serve(Options),
    Status,
    Tasks,
    Follow,
    Plan(cli::Plan),
    Helper {
        read_only: bool,
        datasets: Option<String>,
        shares: bool,
        smb_users: bool,
        accounts: bool,
    },
    Version,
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
                shares: false,
                smb_users: false,
                accounts: false,
            }),
            ["helper", "--read-only"] => Ok(Self::Helper {
                read_only: true,
                datasets: None,
                shares: false,
                smb_users: false,
                accounts: false,
            }),
            ["helper", "--datasets", name, rest @ ..]
                if !name.is_empty()
                    && !name.starts_with('-')
                    && matches!(
                        rest,
                        [] | ["--shares"]
                            | ["--shares", "--smb-users" | "--accounts"]
                            | ["--shares", "--smb-users", "--accounts"]
                    ) =>
            {
                Ok(Self::Helper {
                    read_only: false,
                    datasets: Some((*name).to_owned()),
                    shares: !rest.is_empty(),
                    smb_users: rest.contains(&"--smb-users"),
                    accounts: rest.contains(&"--accounts"),
                })
            }
            ["helper", "--shares", ..] => {
                Err("--shares needs --datasets DATASET before it, which says what may be shared.")
            }
            ["helper", ..] => Err(
                "helper takes either --read-only or --datasets DATASET [--shares [--smb-users] [--accounts]].",
            ),
            ["--version"] => Ok(Self::Version),
            ["serve", rest @ ..] => Options::parse(rest.iter().copied()).map(Self::Serve),
            _ => Err("Expected serve, status, tasks, plan or helper."),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    port: NonZeroU16,
    read_only: bool,
}

impl Options {
    fn parse<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<Self, &'static str> {
        let mut port = None;
        let mut read_only = false;
        while let Some(option) = args.next() {
            match option {
                "--read-only" if !read_only => read_only = true,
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
            port: port.unwrap_or(NonZeroU16::new(8080).unwrap()),
            read_only,
        })
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let args: Vec<_> = args.iter().map(|arg| arg.to_str().unwrap_or("")).collect();
    let options = match Command::parse(&args) {
        Ok(Command::Serve(options)) => options,
        Ok(Command::Helper {
            read_only,
            datasets,
            shares,
            smb_users,
            accounts,
        }) => {
            return helper(read_only, datasets.as_deref(), |grants| {
                grants
                    .with_shares(shares)
                    .with_smb_users(smb_users)
                    .with_accounts(accounts)
            });
        }
        Ok(Command::Version) => {
            println!("zino {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(command) => return local(command),
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    zino_system::host::keep_out_of_core_dumps();
    let account = match invoking_account() {
        Ok(account) => account,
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
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, options.port.get()));
        let listener = match TcpListener::bind(address).await {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("zino: cannot listen on {address}: {error}");
                return ExitCode::FAILURE;
            }
        };
        let access = if options.read_only {
            "read-only"
        } else {
            "changes through `sudo zino helper`"
        };
        println!("Mode       foreground · {access}");
        println!("Listen     http://{address}");
        println!("Login      {} via PAM (service login)", account.name);
        println!("Install    none");
        let socket = helper::socket_path(account.uid);
        let app = App::new(OpenZfs, Pam, account, options.port.get());
        // Writes go only through the helper; --read-only never contacts it.
        if !options.read_only {
            app.enable_writes(socket);
            tokio::spawn(app.clone().follow());
        }
        tokio::spawn(app.clone().measure());
        server::serve(listener, router(app), stop()).await;
        ExitCode::SUCCESS
    });
    // A PAM module may still hang in its own thread.
    runtime.shutdown_background();
    code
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
        eprintln!("zino: refusing to run as root. Start it as an unprivileged account.");
        return ExitCode::FAILURE;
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
            Command::Plan(plan) => cli::plan(&OpenZfs, &plan, &mut out, &mut err).await,
            Command::Serve(_) | Command::Helper { .. } | Command::Version => {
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

fn operator_uid(value: Option<&str>) -> Option<u32> {
    value?.parse().ok().filter(|&uid| uid != 0)
}

/// Serve scrub and TRIM requests for the account that ran sudo (ADR 0022),
/// plus dataset requests within an explicit subtree (ADR 0023).
fn helper(
    read_only: bool,
    datasets: Option<&str>,
    further: impl FnOnce(helper::Grants) -> helper::Grants,
) -> ExitCode {
    if !zino_web::pam::running_as_root() {
        eprintln!("zino: start the helper with sudo: sudo zino helper");
        return ExitCode::FAILURE;
    }
    zino_system::host::keep_out_of_core_dumps();
    // A full sudo rule lets the caller choose this; such a caller is root anyway.
    let Some(uid) = operator_uid(std::env::var("SUDO_UID").ok().as_deref()) else {
        eprintln!(
            "zino: the helper serves the account that ran sudo; SUDO_UID is missing or root."
        );
        return ExitCode::FAILURE;
    };
    let Ok(account) = zino_web::pam::account(uid) else {
        eprintln!("zino: cannot resolve the account for UID {uid}.");
        return ExitCode::FAILURE;
    };
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    runtime.block_on(async {
        // Resolve before binding, so a refused grant never serves anything.
        let grants = match datasets {
            None => helper::Grants::default(),
            Some(name) => match helper::resolve(&helper::System, name).await {
                Ok(grant) => further(helper::Grants::dataset(grant)),
                Err(error) => {
                    let why = match error {
                        helper::GrantError::InvalidName => "is not a filesystem or volume name",
                        helper::GrantError::Missing => "is not an imported filesystem or volume",
                        helper::GrantError::Unreadable => "could not be read from native state",
                    };
                    eprintln!("zino: --datasets {name} {why}. Nothing is served.");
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
                eprintln!("zino: a helper already serves {}.", account.name);
                return ExitCode::FAILURE;
            }
            Err(helper::StartError::UnsafeDirectory) => {
                eprintln!(
                    "zino: {} is not a directory owned by root and closed to others.",
                    helper::SOCKET_DIR
                );
                return ExitCode::FAILURE;
            }
            Err(helper::StartError::Io(error)) => {
                eprintln!("zino: cannot create {}: {error}", listen.socket.display());
                return ExitCode::FAILURE;
            }
        };
        let datasets = listen.grants.datasets();
        let mode = match (datasets, read_only) {
            (_, true) => "read-only, changes nothing".to_owned(),
            ([], false) => "scrub and TRIM".to_owned(),
            (grants, false) => format!(
                "scrub and TRIM, datasets{} in {}{}{}",
                if listen.grants.shares() {
                    " and their shares"
                } else {
                    ""
                },
                grants
                    .iter()
                    .map(|grant| grant.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                if listen.grants.smb_users() {
                    ", SMB accounts"
                } else {
                    ""
                },
                if listen.grants.accounts() {
                    ", Linux accounts and groups"
                } else {
                    ""
                }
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
                zino_core::format::rfc3339(std::time::SystemTime::now())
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
    fn the_port_is_selected_only_at_startup() {
        let serve = Options::parse([].into_iter()).unwrap();
        assert_eq!(serve.port.get(), 8080);
        assert!(!serve.read_only, "writes need the helper but are offered");
        let read_only = Options::parse(["--read-only"].into_iter()).unwrap();
        assert!(read_only.read_only);
        assert_eq!(read_only.port, serve.port);
        let last = Options::parse(["--port", "65535"].into_iter()).unwrap();
        assert_eq!(last.port.get(), 65535);
    }

    #[test]
    fn invalid_options_never_fall_back_to_another_command_or_port() {
        for args in [
            "",
            "live",
            "demo",
            "serve demo",
            "serve --live",
            "serve --read-only --read-only",
            "serve --port",
            "serve --port 0",
            "serve --port 65536",
            "serve --port +80",
            "serve --port 80 --port 81",
            "serve --listen 0.0.0.0",
            "serve --config file",
            "serve --version",
            "--version extra",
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
            "helper --shares",
            "helper --shares --datasets tank",
            "helper --read-only --shares",
            "helper --datasets tank --shares --shares",
            "helper --smb-users",
            "helper --datasets tank --smb-users",
            "helper --datasets tank --smb-users --shares",
            "helper --datasets tank --shares --smb-users --smb-users",
            "helper --accounts",
            "helper --datasets tank --accounts",
            "helper --datasets tank --shares --accounts --accounts",
            "serve --datasets tank",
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
    fn a_wrong_helper_command_is_told_what_it_needs() {
        let message = |args: &[&str]| Command::parse(args).unwrap_err();
        assert!(message(&["helper", "--shares"]).starts_with("--shares needs --datasets"));
        assert!(message(&["helper", "extra"]).starts_with("helper takes either"));
    }

    #[test]
    fn local_commands_are_distinct_from_listeners() {
        assert_eq!(Command::parse(&["status"]), Ok(Command::Status));
        assert_eq!(Command::parse(&["tasks"]), Ok(Command::Tasks));
        assert_eq!(Command::parse(&["tasks", "follow"]), Ok(Command::Follow));
        assert_eq!(
            Command::parse(&["helper"]),
            Ok(Command::Helper {
                read_only: false,
                datasets: None,
                shares: false,
                smb_users: false,
                accounts: false
            })
        );
        assert_eq!(
            Command::parse(&["helper", "--read-only"]),
            Ok(Command::Helper {
                read_only: true,
                datasets: None,
                shares: false,
                smb_users: false,
                accounts: false
            })
        );
        assert_eq!(
            Command::parse(&["plan", "scrub", "pause", "tank"]),
            Ok(Command::Plan(cli::Plan::Maintenance(
                zino_core::maintenance::Op::ScrubPause,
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
                datasets: Some("tank/media".into()),
                shares: false,
                smb_users: false,
                accounts: false
            })
        );
        assert_eq!(
            Command::parse(&["helper", "--datasets", "tank/media", "--shares"]),
            Ok(Command::Helper {
                read_only: false,
                datasets: Some("tank/media".into()),
                shares: true,
                smb_users: false,
                accounts: false
            })
        );
        assert!(matches!(
            Command::parse(&["helper", "--datasets", "tank", "--shares", "--smb-users"]),
            Ok(Command::Helper {
                shares: true,
                smb_users: true,
                accounts: false,
                ..
            })
        ));
        for (args, both) in [
            ("helper --datasets tank --shares --accounts", false),
            (
                "helper --datasets tank --shares --smb-users --accounts",
                true,
            ),
        ] {
            let args: Vec<_> = args.split_whitespace().collect();
            let Ok(Command::Helper {
                shares: true,
                smb_users,
                accounts: true,
                ..
            }) = Command::parse(&args)
            else {
                panic!("{args:?}")
            };
            assert_eq!(smb_users, both);
        }
        assert!(matches!(
            Command::parse(&["serve", "--port", "18082"]),
            Ok(Command::Serve(_))
        ));
    }
}
