# 0056. Control services, power, clock and name through separate grants

**Status:** Accepted; used by [Control the host](../../openspec/changes/control-the-host/proposal.md)

## Context

Operators want to restart Samba, read a log or shut the host down without a shell. Each of these is small, but together they would be a general administration panel, which [Cockpit](0011-standalone-over-cockpit.md) already is.

## Decision

- One helper option for each: `--services`, `--power`, `--clock` and `--hostname`. None implies another.
- `--services` starts, stops, restarts and reloads only units of a fixed list that belong to storage and sharing: Samba, NFS, ZED, smartd, sanoid and the units of Zino's own schedules. It enables and disables nothing.
- `--power` runs `systemctl reboot` or `poweroff` after a review that names running scrubs, resilvers, jobs on files, connected clients and saved values that then begin to count. Stopping a write of ZFS halfway stays impossible.
- `--clock` sets the time zone and switches the synchronization of the time service in use. Zino never sets a time by hand.
- `--hostname` changes the static name with `hostnamectl`. The review names what carries the old name: shares, the address of Zino and certificates.
- Logs are the journal of the same units, read by `serve` with its membership in `systemd-journal`. Administrators only.
- The network is only shown, from `ip -json` and `resolvectl`, with the program that configures it. Changes need a timer that takes them back unless someone confirms the new connection, and an ADR of their own.
- DNS, firewall, updates of packages and the kernel stay outside.

## Alternatives

- **One grant for the host** is easier to set and gives a web process the power switch together with a log.
- **Any unit by name** would be a way to root through a unit that runs a program of an account.
- **`zbus`** instead of commands: no need so far ([ADR 0006](0006-systemd-task-management.md)).
- **Leaving it to Cockpit**, which many hosts have. It stays the answer for everything not on the list.

## Consequences

Four more options in the threat model. A `serve` that was taken over can switch the host off if `--power` is set, so the installation guide leaves it out of the example.
