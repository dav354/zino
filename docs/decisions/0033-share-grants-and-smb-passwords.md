# 0033. Grant share changes explicitly and pass SMB passwords through Apply only

**Status:** Accepted, guest probe pending; scheduled for 0.4

## Context

[ADR 0005](0005-native-configuration-dropins.md) says which files zfsui may own, not who may write them. Existing helper grants cover pools and datasets, so an upgrade must not let them publish data on the network. Samba also cannot check Linux password hashes: each SMB user needs an entry in Samba's own password database, and nothing in the plan said who creates it.

## Decision

- Add a separate `--shares` grant for owned Samba and NFS fragments and the reload of the affected service. It allows shares only for datasets inside a `--datasets` grant. Existing commands gain nothing.
- Add a separate `--smb-users` grant to create, enable, disable and remove Samba entries and set their password for existing Linux accounts. Refuse root and system accounts.
- Follow [ADR 0026](0026-encryption-key-input.md) for the password: entered twice at Apply, never in a preview, plan, log or history. The helper writes it to the standard input of `smbpasswd -s` and overwrites its buffers.
- Show Samba accounts as present, disabled or missing. Never read or export password hashes.
- Creating a Linux account stays a separate reviewed operation.

## Alternatives

- Synchronizing with the Linux password needs a PAM module or a stored password.
- Leaving `smbpasswd` to the terminal keeps the helper smaller, but the share wizard could not produce a share anyone can open.
- Including shares in `--datasets` would silently extend existing sudoers rules.

## Consequences

SMB and Linux passwords can differ, and the interface must say so. Domain members and other password backends stay view-only. Probe in the Debian guest: input without a terminal, password policy errors, disabled accounts, process arguments and logs for the test password, and access from a second machine.
