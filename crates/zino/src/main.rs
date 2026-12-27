//! Foreground explorer, helper and local commands.

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::runtime::{Builder, Runtime};
use tokio::signal::unix::{SignalKind, signal};
use zino::cli;
use zino_helper as helper;
use zino_system::accounts::{self, AccountError, Entry, invoking_entry, unprivileged_uid};
use zino_system::host::OpenZfs;
use zino_web::origin::Origin;
use zino_web::server;
use zino_web::web::{App, Pam, router};

const USAGE: &str = "\
Usage: zino serve [--read-only] [--port PORT] [--origin https://NAME]
       zino status
       zino tasks [follow]
       zino plan scrub start|errors|pause|stop POOL
       zino plan trim start|suspend|cancel POOL
       zino plan snapshot DATASET@NAME [--recursive]
       zino plan set DATASET PROPERTY=VALUE
       zino plan inherit DATASET PROPERTY
       sudo zino helper [--user NAME] [--read-only | --datasets DATASET... [--restore] [--shares [--smb-users] [--accounts]]]
       zino --version

serve listens on 127.0.0.1 (default port 8080).
--origin also accepts requests that a reverse proxy passes on for that address.
serve requires the Linux password of the account running Zino.
Use serve --read-only to refuse every change.
status, tasks and plan read the host as the calling user, without a listener.
plan previews a change like the browser and never applies it.
helper carries out changes from your own serve as root; start it with sudo.
--user serves the account NAME instead of the one that ran sudo.
Without --datasets it allows only scrub and TRIM.
--datasets also allows dataset and snapshot changes, including destruction and rollback, under DATASET. Repeat it for more than one.
--restore also allows restoring files in the service, anywhere in these datasets.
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
    Helper(HelperOptions),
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
            ["helper", rest @ ..] => HelperOptions::parse(rest).map(Self::Helper),
            ["--version"] => Ok(Self::Version),
            ["serve", rest @ ..] => Options::parse(rest.iter().copied()).map(Self::Serve),
            _ => Err("Expected serve, status, tasks, plan or helper."),
        }
    }
}

/// Whom the helper serves and what it may change.
#[derive(Debug, Default, PartialEq, Eq)]
struct HelperOptions {
    /// Without it, the account that ran sudo.
    user: Option<String>,
    read_only: bool,
    datasets: Vec<String>,
    restore: bool,
    shares: bool,
    smb_users: bool,
    accounts: bool,
}

impl HelperOptions {
    /// Each option needs the one before it, so their order is fixed.
    fn parse(args: &[&str]) -> Result<Self, &'static str> {
        const USAGE: &str = "helper takes [--user NAME] and then either --read-only or --datasets DATASET... [--restore] [--shares [--smb-users] [--accounts]].";
        let value = |text: &str| !text.is_empty() && !text.starts_with('-');
        let mut options = Self::default();
        let mut rest = args;
        if let ["--user", name, then @ ..] = rest {
            options.user = Some(value(name).then(|| (*name).to_owned()).ok_or(USAGE)?);
            rest = then;
        }
        if let ["--read-only"] = rest {
            options.read_only = true;
            return Ok(options);
        }
        while let ["--datasets", name, then @ ..] = rest {
            if !value(name) || options.datasets.iter().any(|known| known == name) {
                return Err(USAGE);
            }
            options.datasets.push((*name).to_owned());
            rest = then;
        }
        if let (true, ["--shares", ..]) = (options.datasets.is_empty(), rest) {
            return Err(
                "--shares needs --datasets DATASET before it, which says what may be shared.",
            );
        }
        let mut next = |option| match rest {
            [first, then @ ..] if *first == option => {
                rest = then;
                true
            }
            _ => false,
        };
        options.restore = !options.datasets.is_empty() && next("--restore");
        options.shares = !options.datasets.is_empty() && next("--shares");
        options.smb_users = options.shares && next("--smb-users");
        options.accounts = options.shares && next("--accounts");
        rest.is_empty().then_some(options).ok_or(USAGE)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    port: Option<NonZeroU16>,
    read_only: bool,
    origin: Option<Origin>,
}

impl Options {
    fn parse<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<Self, &'static str> {
        let mut port = None;
        let mut read_only = false;
        let mut origin = None;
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
                "--origin" if origin.is_none() => {
                    origin = Some(args.next().and_then(|s| s.parse().ok()).ok_or(
                        "--origin needs an address such as https://nas.example, without a path.",
                    )?);
                }
                _ => return Err("Unknown or repeated option."),
            }
        }
        Ok(Self {
            port,
            read_only,
            origin,
        })
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let args: Vec<_> = args.iter().map(|arg| arg.to_str().unwrap_or("")).collect();
    let options = match Command::parse(&args) {
        Ok(Command::Serve(options)) => options,
        Ok(Command::Helper(options)) => return helper(&options),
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
    // SAFETY: the only call, before the runtime or anything else opens a file.
    let passed = match unsafe { server::passed() } {
        Ok(Some(_)) if options.port.is_some() => {
            eprintln!("zino: systemd passes the socket, so --port has no effect. Remove it.");
            return ExitCode::FAILURE;
        }
        Ok(passed) => passed,
        Err(error) => {
            eprintln!("zino: cannot use the socket from systemd: {error}.");
            return ExitCode::FAILURE;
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
        let (service, account) = (entry.is_service(), entry.account);
        let port = options.port.map_or(8080, NonZeroU16::get);
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let listener = match passed {
            Some(listener) => TcpListener::from_std(listener),
            None => TcpListener::bind(address).await,
        };
        let listening = listener.and_then(|l| l.local_addr().map(|address| (l, address)));
        let (listener, address) = match listening {
            Ok(listening) => listening,
            Err(error) => {
                eprintln!("zino: cannot listen on {address}: {error}");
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
        println!("Listen     http://{address}");
        if service {
            println!("Login      Linux accounts through the helper");
        } else {
            println!("Login      {} via PAM (service login)", account.name);
            println!("Install    none");
        }
        let socket = helper::socket_path(account.uid);
        let app = App::new(OpenZfs, Pam, account, address.port());
        if let Some(origin) = options.origin {
            app.accept_origin(origin);
        }
        if service {
            app.sign_in_through(socket.clone());
        }
        // systemd names the directory; a run in a terminal writes no files (ADR 0037).
        let history = std::env::var_os("STATE_DIRECTORY")
            .map(|directory| Arc::new(PathBuf::from(directory).join("history.json")));
        if let Some(file) = history.clone() {
            let metrics = app.metrics().clone();
            metrics.restore(&file);
            tokio::spawn(async move { metrics.save_regularly(&file).await });
        }
        // Writes go only through the helper; --read-only asks it for sign-ins at most.
        if !options.read_only {
            app.enable_writes(socket);
            tokio::spawn(app.clone().follow());
        }
        tokio::spawn(app.clone().measure());
        server::serve(listener, router(app.clone()), stop()).await;
        if let Some(file) = history {
            app.metrics().save(&file).await;
        }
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
            Command::Serve(_) | Command::Helper(_) | Command::Version => {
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

/// The account that the helper serves: the named one, else the one that ran sudo.
fn operator(user: Option<&str>) -> Result<Entry, String> {
    if let Some(name) = user {
        let entry = accounts::named(name).ok_or_else(|| format!("there is no account {name}."))?;
        return match entry.account.uid {
            0 => Err("the helper never serves root. Name another account with --user.".into()),
            _ => Ok(entry),
        };
    }
    // A full sudo rule lets the caller choose this; such a caller is root anyway.
    let uid = operator_uid(std::env::var("SUDO_UID").ok().as_deref())
        .ok_or("the helper serves the account that ran sudo; SUDO_UID is missing or root. Name one with --user.")?;
    accounts::entry(uid).map_err(|_| format!("cannot resolve the account for UID {uid}."))
}

/// Serve scrub and TRIM requests of one account (ADR 0022), plus dataset requests within
/// explicit subtrees (ADR 0023) and the sign-in of the installed service (ADR 0049).
fn helper(options: &HelperOptions) -> ExitCode {
    if !accounts::running_as_root() {
        eprintln!("zino: start the helper with sudo: sudo zino helper");
        return ExitCode::FAILURE;
    }
    zino_system::host::keep_out_of_core_dumps();
    let entry = match operator(options.user.as_deref()) {
        Ok(entry) => entry,
        Err(why) => {
            eprintln!("zino: {why}");
            return ExitCode::FAILURE;
        }
    };
    // Somebody who runs `serve` themselves must not get a way to test other passwords.
    let sign_in = options.user.is_some() && entry.is_service();
    if options.restore && !sign_in {
        eprintln!(
            "zino: --restore needs --user with an account without a login shell. For every other account the helper restores files where that account could write."
        );
        return ExitCode::from(2);
    }
    let restore = match (sign_in, options.restore) {
        (false, _) => helper::Restore::AsPeer,
        (true, false) => helper::Restore::Refused,
        (true, true) => helper::Restore::Granted,
    };
    let (account, read_only) = (entry.account, options.read_only);
    let uid = account.uid;
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    runtime.block_on(async {
        // Resolve before binding, so a refused grant never serves anything.
        let mut granted = Vec::new();
        for name in &options.datasets {
            match helper::resolve(&helper::System, name).await {
                Ok(grant) => granted.push(grant),
                Err(error) => {
                    let (why, code) = match error {
                        // Trying again never helps.
                        helper::GrantError::InvalidName => {
                            ("is not a filesystem or volume name", ExitCode::from(2))
                        }
                        helper::GrantError::Missing => {
                            ("is not an imported filesystem or volume", ExitCode::FAILURE)
                        }
                        helper::GrantError::Unreadable => {
                            ("could not be read from native state", ExitCode::FAILURE)
                        }
                    };
                    eprintln!("zino: --datasets {name} {why}. Nothing is served.");
                    return code;
                }
            }
        }
        let listen = helper::Listen {
            socket: helper::socket_path(uid),
            operator: uid,
            directory_owner: 0,
            read_only,
            grants: helper::Grants::new(granted)
                .with_restore(restore)
                .with_shares(options.shares)
                .with_smb_users(options.smb_users)
                .with_people(options.accounts),
            sign_in,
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
                if listen.grants.people() {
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
        if sign_in {
            println!("Login      verifies Linux accounts for {}", account.name);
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
        assert_eq!(serve.port, None);
        assert_eq!(serve.origin, None);
        assert!(!serve.read_only, "writes need the helper but are offered");
        let read_only = Options::parse(["--read-only"].into_iter()).unwrap();
        assert!(read_only.read_only);
        assert_eq!(read_only.port, serve.port);
        let last = Options::parse(["--port", "65535"].into_iter()).unwrap();
        assert_eq!(last.port, NonZeroU16::new(65535));
        let origin = Options::parse(["--origin", "https://nas.example"].into_iter()).unwrap();
        assert_eq!(origin.origin, "https://nas.example".parse().ok());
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
            "serve --origin",
            "serve --origin http://nas.example",
            "serve --origin https://nas.example/zino",
            "serve --origin https://",
            "serve --origin https://a --origin https://a",
            "status --origin https://nas.example",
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
            "helper --user",
            "helper --user zino --user zino",
            "helper --user --read-only",
            "helper --datasets tank --user zino",
            "helper --read-only --user zino",
            "helper --user zino --shares",
            "helper --datasets tank --shares --datasets backup",
            "helper --datasets=tank",
            "helper --shares",
            "helper --shares --datasets tank",
            "helper --read-only --shares",
            "helper --datasets tank --shares --shares",
            "helper --smb-users",
            "helper --restore",
            "helper --read-only --restore",
            "helper --datasets tank --shares --restore",
            "helper --datasets tank --restore --restore",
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
    fn helper_options_say_whom_it_serves_and_what_it_may_change() {
        let datasets = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        let one = || HelperOptions {
            datasets: datasets(&["tank"]),
            shares: true,
            ..HelperOptions::default()
        };
        for (args, expected) in [
            ("", HelperOptions::default()),
            (
                "--read-only",
                HelperOptions {
                    read_only: true,
                    ..HelperOptions::default()
                },
            ),
            (
                "--user zino",
                HelperOptions {
                    user: Some("zino".into()),
                    ..HelperOptions::default()
                },
            ),
            (
                "--user zino --datasets tank --datasets backup/media --shares --smb-users --accounts",
                HelperOptions {
                    user: Some("zino".into()),
                    datasets: datasets(&["tank", "backup/media"]),
                    smb_users: true,
                    accounts: true,
                    ..one()
                },
            ),
            (
                "--datasets tank/media",
                HelperOptions {
                    datasets: datasets(&["tank/media"]),
                    ..HelperOptions::default()
                },
            ),
            ("--datasets tank --shares", one()),
            (
                "--user zino --datasets tank --restore --shares",
                HelperOptions {
                    user: Some("zino".into()),
                    restore: true,
                    ..one()
                },
            ),
            (
                "--datasets tank --shares --smb-users",
                HelperOptions {
                    smb_users: true,
                    ..one()
                },
            ),
            (
                "--datasets tank --shares --accounts",
                HelperOptions {
                    accounts: true,
                    ..one()
                },
            ),
        ] {
            let words: Vec<_> = args.split_whitespace().collect();
            assert_eq!(HelperOptions::parse(&words), Ok(expected), "{args}");
        }
        // systemd passes a quoted name as one argument.
        let spaced = HelperOptions::parse(&["--datasets", "tank/my data"]).unwrap();
        assert_eq!(spaced.datasets, ["tank/my data"]);
    }

    #[test]
    fn a_wrong_helper_command_is_told_what_it_needs() {
        let message = |args: &[&str]| Command::parse(args).unwrap_err();
        assert!(message(&["helper", "--shares"]).starts_with("--shares needs --datasets"));
        assert!(message(&["helper", "extra"]).starts_with("helper takes"));
    }

    #[test]
    fn local_commands_are_distinct_from_listeners() {
        assert_eq!(Command::parse(&["status"]), Ok(Command::Status));
        assert_eq!(Command::parse(&["tasks"]), Ok(Command::Tasks));
        assert_eq!(Command::parse(&["tasks", "follow"]), Ok(Command::Follow));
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
        assert!(matches!(
            Command::parse(&["serve", "--port", "18082"]),
            Ok(Command::Serve(_))
        ));
    }
}
