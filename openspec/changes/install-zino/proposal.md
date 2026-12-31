# Install Zino

**Status: approved on 2026-12-25.** First change of 0.5. The decisions are in ADRs [0048](../../../docs/decisions/0048-debian-package.md), [0049](../../../docs/decisions/0049-service-account-and-grants.md) and [0050](../../../docs/decisions/0050-loopback-listener.md).

## Why

A trial on Proxmox VE needed two terminals, a binary that only started through `ld-linux`, a path the account could read and a `SUDO_UID` set by hand, because Proxmox VE has no `sudo`. After logout or reboot nothing ran. A tester outside the project would have given up.

## What Changes

- One Debian package for Debian 13, Ubuntu 26.04 and Proxmox VE 9, on amd64 and arm64, attached to each release.
- Two systemd services: the web interface as the account `zino`, the helper as root. Both start at boot.
- One file, `/etc/default/zino`, holds what the helper may change.
- Sign in with a Linux account and its password. `root` and members of `sudo` may do everything the helper was granted, members of `zino-viewer` may only look, everybody else is refused. `zino` is only the service account.
- The task history and the journal name the person who made a change.
- A review warns when a change concerns the dataset the host runs from. Nothing is refused because of it.
- An address for a reverse proxy, which provides HTTPS.
- The metric history survives a restart.
- Update, downgrade, removal and purge leave pools, shares, accounts and native services alone.

After this change, installing takes two commands:

```sh
apt install ./zino_0.5.0_amd64.deb
editor /etc/default/zino && systemctl restart zino-helper   # to change more than scrub and TRIM
```

Not in this change: OIDC, a role between looking and changing everything, TOML, an apt repository, the guided setup, HTTPS in Zino itself, a bundled proxy and editing `smb.conf`. The interface already shows the command for the Samba include. The configurator will later print the `apt` command and `/etc/default/zino`; it builds no packages.

## Capabilities

### New Capabilities

- `installation`: [Package, services, grants, update and removal](specs/installation/spec.md).

### Modified Capabilities

- `write-helper`: [Name the account, several datasets, verify a sign-in, warn about the running system](specs/write-helper/spec.md).
- `explorer-access`: [Listener from systemd, one external address, sign-in and roles](specs/explorer-access/spec.md).
- `live-metrics`: [Saved history](specs/live-metrics/spec.md).

## Impact

New packaging files, a build step in the release workflow, a new helper request for the sign-in and small changes to startup, the host check and the metric history. No new Rust dependency. The foreground commands keep working and still write nothing. See the [design](design.md) and [tasks](tasks.md).
