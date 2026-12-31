//! `/etc/passwd` and `/etc/group` in memory, with the native commands that change them, and the
//! accounts that sign in to the installed service.

use zino_core::accounts::Role;
use zino_core::change::Passphrase;
use zino_helper::Found;
use zino_system::pam::LoginError;

/// All have the password `correct`. PAM refuses `locked` and `expired` nevertheless.
pub fn account(name: &str) -> Option<Found> {
    let (uid, role) = match name {
        "root" => (0, Some(Role::Administrator)),
        "ada" | "locked" | "expired" => (4_000_000_001, Some(Role::Administrator)),
        "vera" => (4_000_000_002, Some(Role::Viewer)),
        "oscar" => (4_000_000_003, None),
        // The service itself, whatever its groups are.
        "zino" => (zino_system::host::ids().0, Some(Role::Administrator)),
        _ => return None,
    };
    let name = name.to_owned();
    Some(Found { uid, name, role })
}

pub fn verify(name: &str, password: &Passphrase) -> Result<(), LoginError> {
    match (name, password.bytes()) {
        ("ada", b"broken-pam") => Err(LoginError::Unavailable(19)),
        ("locked" | "expired", _) => Err(LoginError::Denied(13)),
        (_, b"correct") => Ok(()),
        _ => Err(LoginError::Denied(7)),
    }
}

/// The two files after a command.
pub fn change(users: &str, groups: &str, program: &str, args: &[String]) -> (String, String) {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let next = 1500 + users.lines().count() + groups.lines().count();
    let group = |name: &str| format!("{groups}{name}:x:{next}:\n");
    match (program, args.as_slice()) {
        ("/usr/sbin/useradd", ["-M", "-s", shell, "-U", name]) => (
            format!("{users}{name}:x:{next}:{next}::/home/{name}:{shell}\n"),
            group(name),
        ),
        ("/usr/sbin/groupadd", [name]) => (users.into(), group(name)),
        ("/usr/bin/gpasswd", [option @ ("-a" | "-d"), member, name]) => {
            let changed = groups.lines().map(|line| {
                let (rest, members) = line.rsplit_once(':').unwrap();
                if !line.starts_with(&format!("{name}:")) {
                    return format!("{line}\n");
                }
                let mut members: Vec<_> = members.split(',').filter(|m| !m.is_empty()).collect();
                members.retain(|known| known != member);
                members.extend((*option == "-a").then_some(*member));
                format!("{rest}:{}\n", members.join(","))
            });
            (users.into(), changed.collect())
        }
        other => panic!("unexpected {other:?}"),
    }
}
