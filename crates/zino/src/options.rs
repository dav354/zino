//! The command line. Local commands never take listener options (ADR 0019).

use std::num::NonZeroU16;

use zino::cli;
use zino::support::Contents;
use zino_core::config::HOST_FILE;
use zino_web::origin::Origin;

pub(crate) const USAGE: &str = "\
Usage: zino serve [--read-only] [--port PORT] [--origin https://NAME]
       zino status
       zino tasks [follow]
       zino support [--names] [--no-log]
       zino plan scrub start|errors|pause|stop POOL
       zino plan trim start|suspend|cancel POOL
       zino plan snapshot DATASET@NAME [--recursive]
       zino plan set DATASET PROPERTY=VALUE
       zino plan inherit DATASET PROPERTY
       zino auth test [FILE]
       sudo zino helper [--user NAME] [--read-only | [--datasets DATASET... [--restore] [--shares [--smb-users] [--accounts]]] [--schedules] [--pool-upgrade POOL...] [--module-parameters]]
       zino --version
       zino --help

serve listens on a socket that only your account and root reach, and prints the SSH command that leads to it.
--port listens on that port of 127.0.0.1 instead, where every account of the host can connect.
--origin also accepts requests that a reverse proxy passes on for that address.
In the installed service every Linux account signs in: root and members of sudo change things, members of zino-viewer look.
Started by yourself, serve takes only the password of your own account.
Use serve --read-only to refuse every change.
status, tasks, support and plan read the host as the calling user, without a listener.
support prints a report for a bug report. Names are replaced unless --names is given; --no-log leaves out the log.
plan previews a change like the browser and never applies it.
auth test tries the identity providers in /etc/zino/config.toml, or in FILE before it takes its place.
helper carries out changes from serve as root. The service has its own; otherwise start it with sudo.
--user serves the account NAME instead of the one that ran sudo.
Without --datasets it allows only scrub and TRIM.
--datasets also allows dataset and snapshot changes, including destruction and rollback, under DATASET. Repeat it for more than one.
--restore also allows restoring files in the service, anywhere in these datasets.
--shares also allows sharing them over the network and changing who owns their top directories.
--smb-users also allows changing which accounts can sign in over SMB and their SMB passwords.
--accounts also allows creating Linux accounts without a login and groups, and changing members.
--schedules, after everything about datasets, allows changing when pools are scrubbed and trimmed.
--pool-upgrade, after --schedules, allows enabling the features that the named pool lacks, which cannot be undone. Repeat it for more than one.
--module-parameters, always last, allows changing the parameters of the ZFS module. A wrong one can keep the host from starting.";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Serve(Options),
    Status,
    Tasks,
    Follow,
    Support(Contents),
    Plan(cli::Plan),
    Helper(HelperOptions),
    /// The file with the settings to try.
    AuthTest(String),
    Version,
    Help,
}

impl Command {
    pub(crate) fn parse(args: &[&str]) -> Result<Self, &'static str> {
        match args {
            ["status"] => Ok(Self::Status),
            ["tasks"] => Ok(Self::Tasks),
            ["tasks", "follow"] => Ok(Self::Follow),
            ["status" | "tasks", ..] => Err("status, tasks and tasks follow take no options."),
            ["support", rest @ ..] => {
                let (names, no_log) = match rest {
                    [] => (false, false),
                    ["--names"] => (true, false),
                    ["--no-log"] => (false, true),
                    ["--names", "--no-log"] | ["--no-log", "--names"] => (true, true),
                    _ => return Err("support takes only --names and --no-log."),
                };
                Ok(Self::Support(Contents {
                    names,
                    log: !no_log,
                }))
            }
            ["plan", rest @ ..] => cli::Plan::parse(rest).map(Self::Plan),
            ["helper", rest @ ..] => HelperOptions::parse(rest).map(Self::Helper),
            ["auth", "test"] => Ok(Self::AuthTest(HOST_FILE.into())),
            ["auth", "test", file] if !file.is_empty() && !file.starts_with('-') => {
                Ok(Self::AuthTest((*file).into()))
            }
            ["auth", ..] => Err("auth takes test [FILE]."),
            ["--version"] => Ok(Self::Version),
            ["--help"] => Ok(Self::Help),
            ["serve", rest @ ..] => Options::parse(rest.iter().copied()).map(Self::Serve),
            _ => Err("Expected serve, status, tasks, support, plan, auth or helper."),
        }
    }
}

/// Whom the helper serves and what it may change.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct HelperOptions {
    /// Without it, the account that ran sudo.
    pub(crate) user: Option<String>,
    pub(crate) read_only: bool,
    pub(crate) datasets: Vec<String>,
    pub(crate) restore: bool,
    pub(crate) shares: bool,
    pub(crate) smb_users: bool,
    pub(crate) accounts: bool,
    pub(crate) schedules: bool,
    pub(crate) pool_upgrades: Vec<String>,
    pub(crate) module_parameters: bool,
}

impl HelperOptions {
    /// Each option needs the one before it, so their order is fixed.
    pub(crate) fn parse(args: &[&str]) -> Result<Self, &'static str> {
        const USAGE: &str = "helper takes [--user NAME] and then either --read-only or [--datasets DATASET... [--restore] [--shares [--smb-users] [--accounts]]] [--schedules] [--pool-upgrade POOL...] [--module-parameters].";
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
        // These belong to the host, so they need none of the others.
        options.schedules = next("--schedules");
        while let ["--pool-upgrade", name, then @ ..] = rest {
            if !value(name) || options.pool_upgrades.iter().any(|known| known == name) {
                return Err(USAGE);
            }
            options.pool_upgrades.push((*name).to_owned());
            rest = then;
        }
        if let ["--module-parameters", then @ ..] = rest {
            options.module_parameters = true;
            rest = then;
        }
        rest.is_empty().then_some(options).ok_or(USAGE)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) port: Option<NonZeroU16>,
    pub(crate) read_only: bool,
    pub(crate) origin: Option<Origin>,
}

impl Options {
    pub(crate) fn parse<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<Self, &'static str> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
            "--help extra",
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
            "helper --read-only --module-parameters",
            "helper --module-parameters --read-only",
            "helper --module-parameters --datasets tank",
            "helper --module-parameters --module-parameters",
            "helper --read-only --schedules",
            "helper --schedules --datasets tank",
            "helper --module-parameters --schedules",
            "helper --pool-upgrade",
            "helper --pool-upgrade --module-parameters",
            "helper --pool-upgrade tank --pool-upgrade tank",
            "helper --pool-upgrade tank --schedules",
            "helper --pool-upgrade tank --datasets tank",
            "helper --read-only --pool-upgrade tank",
            "helper --module-parameters --pool-upgrade tank",
            "serve --datasets tank",
            "status --datasets tank",
            "support extra",
            "support --names --names",
            "support --port 8080",
            "auth",
            "auth login",
            "auth test --port",
            "auth test a b",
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
                "--module-parameters",
                HelperOptions {
                    module_parameters: true,
                    ..HelperOptions::default()
                },
            ),
            (
                "--datasets tank --shares --schedules --module-parameters",
                HelperOptions {
                    schedules: true,
                    module_parameters: true,
                    ..one()
                },
            ),
            (
                "--schedules --pool-upgrade tank --pool-upgrade backup --module-parameters",
                HelperOptions {
                    schedules: true,
                    pool_upgrades: datasets(&["tank", "backup"]),
                    module_parameters: true,
                    ..HelperOptions::default()
                },
            ),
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
        assert_eq!(Command::parse(&["--help"]), Ok(Command::Help));
        assert_eq!(Command::parse(&["status"]), Ok(Command::Status));
        assert_eq!(Command::parse(&["tasks"]), Ok(Command::Tasks));
        assert_eq!(Command::parse(&["tasks", "follow"]), Ok(Command::Follow));
        let support = |args: &[&str]| match Command::parse(args) {
            Ok(Command::Support(Contents { names, log })) => (names, log),
            other => panic!("{other:?}"),
        };
        assert_eq!(support(&["support"]), (false, true));
        assert_eq!(support(&["support", "--no-log"]), (false, false));
        assert_eq!(support(&["support", "--no-log", "--names"]), (true, false));
        assert_eq!(
            Command::parse(&["plan", "scrub", "pause", "tank"]),
            Ok(Command::Plan(cli::Plan::Maintenance(
                zino_core::maintenance::Op::ScrubPause,
                "tank".into()
            )))
        );
        assert_eq!(
            Command::parse(&["auth", "test"]),
            Ok(Command::AuthTest("/etc/zino/config.toml".into()))
        );
        assert_eq!(
            Command::parse(&["auth", "test", "new.toml"]),
            Ok(Command::AuthTest("new.toml".into()))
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
