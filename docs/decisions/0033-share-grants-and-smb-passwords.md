# 0033. Grant share changes explicitly and pass SMB passwords through Apply only

**Status:** Accepted; the [spec](../../openspec/specs/network-shares/spec.md) has the requirements

## Context

[ADR 0005](0005-native-configuration-dropins.md) says which files Zino may own, not who may write them. Existing helper grants cover pools and datasets, so an upgrade must not let them publish data on the network. Samba also cannot check Linux password hashes: each SMB user needs an entry in Samba's own password database, and nothing in the plan said who creates it.

## Decision

- An NFS client that may write can leave a program there that runs on this host with the rights of its owner, and as root if the export trusts root. So `--shares` also allows `setuid=off` and `devices=off` on the exported filesystems. Zino sets both before it exports anything writable and exports nothing if that fails. The operator can allow both per export, after a warning.
- Add a separate `--shares` grant for owned Samba and NFS fragments and the reload of the affected service. It also allows a restart of the NFS server, which interrupts all its clients, so only as an action with a review that says so: a restart alone, or new versions and threads in `/etc/nfs.conf.d/zino.conf`, which count only after one. A failed change restores the file and restarts again. It allows shares only for datasets inside a `--datasets` grant. Existing commands gain nothing.
- The same grant opens an SMB share to guests, because an NFS export without a password already belongs to it. Guests are off by default, read-only unless chosen otherwise, and named in the review.
- Add a separate `--smb-users` grant to create, enable, disable and remove Samba entries and set their password for existing Linux accounts. Refuse root and system accounts.
- While `testparm` shows `unix password sync` as on, or its value cannot be read, refuse to set or enable the password of an account in a group whose members can become root, also by its primary group. Whoever knows an SMB password may change it over the network, and `smbd` then sets the Linux password as root. So a taken-over `serve` could become root through a member of `sudo`. Disabling and removing stay possible. The page shows the line that turns the sync off; Zino never edits `smb.conf`.
- Follow [ADR 0026](0026-encryption-key-input.md) for the password: entered twice at Apply, never in a preview, plan, log or history. The helper writes it to the standard input of `smbpasswd -s` and overwrites its buffers.
- Show Samba accounts as present, disabled or missing. Never read or export password hashes.
- Creating a Linux account stays a separate reviewed operation.

## Alternatives

- Synchronizing with the Linux password needs a PAM module or a stored password.
- Leaving `smbpasswd` to the terminal keeps the helper smaller, but the share wizard could not produce a share anyone can open.
- Refusing writable exports of filesystems with `setuid=on` is as safe, but every default filesystem has it, so each first export would need a second form. Leaving it to a warning protects nobody who skips it.
- Writing versions and threads without the restart would show settings that do not count yet, and a wrong value would only surface at the next boot.
- Free Samba options in a text field would cover every wish, but `root preexec` and `include` make that a root shell.
- Relying on the `passwd chat` of the distributions, which does not fit and so makes the change fail, leaves the protection to an accident that an update or the operator may correct.
- Refusing accounts of administrators altogether would also hit hosts where the sync is off.
- Including shares in `--datasets` would silently extend existing sudoers rules.

## Consequences

SMB and Linux passwords can differ, and the interface must say so. Domain members and other password backends stay view-only. The [Debian guest](../../tests/vm/README.md#shares) confirmed input without a terminal, access from a second machine and an unchanged Linux password. As root, `smbpasswd` accepts an empty password and ignores the minimum length, so the helper checks both.

The sync was measured in guests with Debian 13 (Samba 4.22.11), Ubuntu 26.04 (4.23.6) and Proxmox VE 9 (4.22.11): all three turn it on, and their default configuration refused the change. With a `passwd chat` that fits, or without that line, it went through. `unix password sync = no` in `[global]` prevents it, also from a file included at the end. The rule about the sync reads groups and the configuration file: it does not know accounts that sudoers names directly, nor a server that has not reloaded the file, and it does not touch passwords set before.
