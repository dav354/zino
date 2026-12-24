//! `/etc/passwd` and `/etc/group` in memory, with the native commands that change them.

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
