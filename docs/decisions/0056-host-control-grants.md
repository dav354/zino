# 0056. Control services, power, clock and name through separate grants

**Status:** Accepted; used by [Control the host](../../openspec/changes/control-the-host/proposal.md)

## Context

Operators want to restart Samba, read a log or shut the host down without a shell. A restart interrupts everybody and can bring back less than there was: locked datasets, a pool that is not imported, a kernel without the ZFS module. Over SSH nothing tells them, and Zino knows much of it already. Each of these is small, but together they would be a general administration panel, which [Cockpit](0011-standalone-over-cockpit.md) already is.

## Decision

- One helper option for each: `--services`, `--power`, `--clock` and `--hostname`. None implies another.
- `--services` starts, stops, restarts and reloads only units of a fixed list that belong to storage and sharing: Samba, NFS, ZED, smartd, sanoid and the units of Zino's own schedules. It enables and disables nothing.
- The review of a restart or shutdown is a page of its own that needs no grant. It names [what ends and what will not come back](../../openspec/changes/control-the-host/design.md) and closes with the native command if the grant is missing.
- `--power` runs `systemctl reboot` or `systemctl poweroff` without further arguments. The helper refuses while a native write runs or while Zino copies or rewrites files. It never forces a restart and never overrides a lock that systemd reports.
- The findings warn. They do not refuse, as in [ADR 0049](0049-service-account-and-grants.md): the host belongs to the operator. Only the name of the host typed in full starts it.
- `--clock` sets the time zone and switches the synchronization of the time service in use. Zino never sets a time by hand.
- `--hostname` changes the static name with `hostnamectl`. The review names what carries the old name: shares, the address of Zino and certificates.
- Logs are the journal of the same units, read by `serve` with its membership in `systemd-journal`. Administrators only.
- The network is only shown, from `ip -json` and `resolvectl`, with the program that configures it. Changes need a timer that takes them back unless someone confirms the new connection, and an ADR of their own.
- DNS, firewall, updates of packages and the kernel stay outside.

## Alternatives

- **One grant for the host** is easier to set and gives a web process the power switch together with a log.
- **Any unit by name** would be a way to root through a unit that runs a program of an account.
- **Only the review, without the action** needs no new right, but leaves the review easy to skip.
- **polkit rules for the account `zino`** would give the web process the right without the helper between.
- **A scheduled restart** would run after a review that no longer holds.
- **`zbus`** instead of commands: no need so far ([ADR 0006](0006-systemd-task-management.md)).
- **Leaving it to Cockpit**, which many hosts have. It stays the answer for everything not on the list.

## Consequences

Four more options in the threat model. A `serve` that was taken over can switch the host off if `--power` is set, so the installation guide leaves it out of the example. The answer to the last request can get lost, so the page says beforehand that the connection will end.
