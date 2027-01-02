//! `zino helper`: whom it serves and what it may change.

use std::process::ExitCode;

use zino_core::dataset::valid_name;
use zino_core::maintenance::valid_pool_name;
use zino_core::reason::Reason;
use zino_helper as helper;
use zino_system::accounts::{self, Entry};
use zino_system::journal;

use crate::options::HelperOptions;
use crate::{runtime, stop};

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
pub(crate) fn run(options: &HelperOptions) -> ExitCode {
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
    // Trying again never helps.
    if let Some(name) = options.datasets.iter().find(|name| !valid_name(name)) {
        eprintln!("zino: --datasets {name} is not a filesystem or volume name. Nothing is served.");
        return ExitCode::from(2);
    }
    let mut upgrades = options.pool_upgrades.iter();
    if let Some(name) = upgrades.find(|name| !valid_pool_name(name)) {
        eprintln!("zino: --pool-upgrade {name} is not a pool name. Nothing is served.");
        return ExitCode::from(2);
    }
    let (account, read_only) = (entry.account, options.read_only);
    let uid = account.uid;
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    runtime.block_on(async {
        let listen = helper::Listen {
            socket: helper::socket_path(uid),
            operator: uid,
            directory_owner: 0,
            read_only,
            grants: helper::Grants::new(&options.datasets)
                .with_restore(restore)
                .with_shares(options.shares)
                .with_smb_users(options.smb_users)
                .with_people(options.accounts)
                .with_schedules(options.schedules)
                .with_upgrades(&options.pool_upgrades)
                .with_parameters(options.module_parameters),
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
        let scope = listen.grants.scope(&helper::System).await;
        let names = &options.datasets;
        let mode = match read_only {
            true => "read-only, changes nothing".to_owned(),
            false => [
                (true, "scrub and TRIM".to_owned()),
                (
                    !names.is_empty(),
                    format!("datasets in {}", names.join(", ")),
                ),
                (options.restore, "file restores".into()),
                (options.shares, "shares".into()),
                (options.smb_users, "SMB accounts".into()),
                (options.accounts, "Linux accounts and groups".into()),
                (options.schedules, "schedules".into()),
                (
                    !options.pool_upgrades.is_empty(),
                    format!("upgrades of {}", options.pool_upgrades.join(", ")),
                ),
                (options.module_parameters, "module parameters".into()),
            ]
            .into_iter()
            .filter_map(|(granted, what)| granted.then_some(what))
            .collect::<Vec<_>>()
            .join(" · "),
        };
        println!("Helper     serving {} (uid {uid}) · {mode}", account.name);
        for grant in &scope.grants {
            println!(
                "Datasets   {} and descendants · dataset GUID {} · pool GUID {}",
                grant.name, grant.guid, grant.pool_guid
            );
        }
        // On standard error, so that it stands out in the journal.
        for (name, reason) in &scope.unavailable {
            let why = match reason {
                Reason::GrantMissing => "is not an imported filesystem or volume",
                _ => "could not be read from native state",
            };
            eprintln!(
                "zino: --datasets {name} {why}. Everything else is served, and this too once it is there."
            );
        }
        if sign_in {
            println!("Login      verifies Linux accounts for {}", account.name);
        }
        println!("Socket     {}", listen.socket.display());
        println!("Stop       Ctrl-C");
        // By hand, journald could not tell an entry from one of another program.
        let attributed = journal::attributed();
        helper::serve(&helper::System, &listen, listener, stop(), |entry| {
            if attributed && let Some(change) = &entry.change {
                let mut fields = change.fields();
                fields.push(("MESSAGE", entry.to_string()));
                fields.push(("PRIORITY", "6".into()));
                fields.push(("SYSLOG_IDENTIFIER", "zino".into()));
                if journal::send(&fields).is_ok() {
                    return;
                }
            }
            eprintln!(
                "{} {entry}",
                zino_core::format::rfc3339(std::time::SystemTime::now())
            );
        })
        .await;
        ExitCode::SUCCESS
    })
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
}
