# Changelog

What changes for users, newest version first. Versions follow [SemVer](https://semver.org).

## 0.4.0 (2026-12-25)

The first release, a preview. Zino shows and manages OpenZFS, SMB and NFS on a Linux server you already run. Your pools, shares and files keep working without it.

### Before you start

- Runs on Debian 13, Ubuntu 26.04 and Proxmox VE 9 with OpenZFS 2.3 or newer. The tests with real pools ran on x86_64. The aarch64 build passes only the tests without a pool.
- There is no installer or package yet. Start `zino serve` in one terminal and, to allow changes, `sudo zino helper` in a second one. Both end with their terminal, shares and running ZFS work do not. The [CLI guide](https://github.com/dav354/zino/blob/v0.4.0/docs/CLI.md) explains each option.
- The page is served only on `127.0.0.1` without TLS, so use an SSH tunnel from another machine. Only the Linux account that runs Zino can sign in, and never root.
- Zino cannot create, import or extend pools or replace disks.
- No real Mac has tested the options for macOS and Time Machine.

### Overview

- The dashboard shows the state of each pool, how many disks it can still lose, its data errors and checkpoints, and the temperatures of its disks.
- Charts show the load of CPU, memory, network and disks for up to a month. They are kept in memory and start over with `serve`.
- Each disk has a page with its health, SMART values and errors. This needs `smartmontools` and the helper.
- A tree leads from each pool to its devices, filesystems and volumes, and shows where each property comes from.
- The task panel follows scrubs, resilvers, TRIM and RAIDZ expansions, also those started over SSH, and shows recent entries of the system journal.
- Choose light, dark or one of 14 palettes. Forms also work without JavaScript.

### Changes

- Every change starts with a review that shows the native command or the lines that change. It stops if the host changed in the meantime.
- The helper changes only what you name at its start: `--datasets`, `--shares`, `--smb-users` and `--accounts`. Without them it only controls scrubs and TRIM. `serve --read-only` refuses every change.

### Pools and datasets

- Start, pause, resume and stop scrubs and TRIM, or scrub only the damaged files.
- Create filesystems and volumes, choose their mountpoint and destroy them after typing their name.
- Change compression, access times, record size, sync, quotas and reservations, several at once if you like. Default quotas for users and groups need OpenZFS 2.4.
- Apply new compression or a new record size to existing files. Rewriting them in place needs OpenZFS 2.3.4.
- Take, compare, clone, roll back and destroy snapshots, or restore a single file from one.
- Create encrypted filesystems, load and unload their keys and change the passphrase.

### Shares

- See every SMB share and NFS export of the host and who defined it. Zino never changes shares from other files, but shows how it would take one over.
- Share a filesystem over SMB or NFS, also in one form when you create it. Zino checks the changes with Samba or the NFS server and restores its former file if they fail. Samba needs one line in `smb.conf`, which Zino shows but does not write.
- For SMB, choose access for each account and group, Previous Versions from snapshots, guests, and options for macOS and Time Machine.
- For NFS, choose which hosts may read or write, change the versions and threads of the server, restart it and see the clients with NFS 4.
- Set the owner and permissions of a share, with access of their own for further accounts and groups, also for existing files.
- Create accounts and groups, change members and set SMB passwords. Zino never deletes an account or a group.

### Terminal and API

- `zino status`, `zino tasks` and `zino plan` show the host, running work and the preview of a change over SSH. They change nothing.
- A JSON API offers pools, the inventory, tasks and metrics to a signed-in session. It is read-only.
