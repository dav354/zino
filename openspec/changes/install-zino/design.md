# Design

The ADRs hold the choices and their alternatives: the [package](../../../docs/decisions/0048-debian-package.md), the [accounts, roles and grants](../../../docs/decisions/0049-service-account-and-grants.md) and the [listener](../../../docs/decisions/0050-loopback-listener.md).

## Measured

On 2026-12-25 in a Debian 13 container with systemd 257, through transient units, a throwaway system account and the PAM service `login`:

| Finding                                                                                                                                                           | Consequence                                                                                                        |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| An account from `sysusers.d` has the shell `nologin` and no valid password. Every sign-in as it fails.                                                            | Nobody signs in as the service account.                                                                            |
| A service without rights can verify only the password of its own account.                                                                                         | The helper verifies every other password.                                                                          |
| `NoNewPrivileges=yes` breaks that check, because `unix_chkpwd` needs its setgid bit. Root needs no `unix_chkpwd`.                                                 | The web unit checks no password and sets it.                                                                       |
| `ProtectSystem=strict` and `ProtectHome=read-only` make OpenZFS report `readonly=on` and `setuid=off` as temporary values for datasets below the protected paths. | The web unit leaves both out: the interface would show wrong values.                                               |
| `PrivateTmp` keeps a dataset on `/var/tmp` mounted in the unit, so `zpool export` fails as busy.                                                                  | Left out as well.                                                                                                  |
| The other options of the web unit change nothing in what every page and `zino` command show, compared with an unrestricted run on all three systems.              | It uses them.                                                                                                      |
| In the web unit, `ProtectKernelModules` makes `/usr/lib/modules` inaccessible, so `modinfo` and `modprobe -D` find no module.                                     | Left out. The unit has no capabilities, so it still cannot load a module.                                          |
| In the helper, `ProtectKernelModules` hides new mounts from the host, and `DevicePolicy=closed` takes away `/dev/zfs`.                                            | Left out. The helper unit only drops capabilities, system calls and address families that no guest scenario needs. |
| A mount made by a unit with `ProtectSystem` never reaches the host.                                                                                               | The helper mounts datasets, so it gets no file system sandbox.                                                     |
| systemd splits `$HELPER_OPTIONS` at spaces and respects quotes: `--datasets "tank/my data"` arrives as two arguments.                                             | No parser of our own.                                                                                              |
| With `KillMode=process` a child outlives `systemctl stop`.                                                                                                        | As [ADR 0030](../../../docs/decisions/0030-native-writes-run-to-completion.md) expects.                            |

## Package

| Path                                                                         | Content                                             | On remove | On purge |
| ---------------------------------------------------------------------------- | --------------------------------------------------- | --------- | -------- |
| `/usr/bin/zino`                                                              | The binary                                          | removed   |          |
| `/usr/lib/systemd/system/zino.socket`                                        | Listener on `127.0.0.1:8080`                        | removed   |          |
| `/usr/lib/systemd/system/zino.service`                                       | `zino serve $SERVE_OPTIONS` as `zino`               | removed   |          |
| `/usr/lib/systemd/system/zino-helper.service`                                | `zino helper --user zino $HELPER_OPTIONS` as root   | removed   |          |
| `/usr/lib/sysusers.d/zino.conf`                                              | The account `zino` and the group `zino-viewer`      | removed   |          |
| `/usr/share/doc/zino/`                                                       | Licences, changelog                                 | removed   |          |
| `/etc/default/zino`                                                          | `SERVE_OPTIONS` and `HELPER_OPTIONS`, with examples | kept      | removed  |
| `/var/lib/zino/`                                                             | Metric history                                      | kept      | removed  |
| Account `zino`, group `zino-viewer`                                          | The account has no password                         | kept      | kept     |
| `/etc/samba/zino.conf`, `/etc/exports.d/zino.exports` and other native files | Shares, written by the helper                       | kept      | kept     |

The package depends only on what the binary links to and on what creates the account. It suggests ZFS, Samba, the NFS server, `rsync` and `smartmontools`, but `apt` does not install them: a ZFS from another source must not be replaced.

## Services

- **Web:** member of `systemd-journal`, because the task history comes from the journal. That group reads every log on the host, so a taken-over web process could too.
- **Helper:** `KillMode=process`, and 90 seconds to stop, because running answers may take [60 seconds](../../../docs/decisions/0030-native-writes-run-to-completion.md). Its umask stays the default of root, because it writes files that Samba and the NFS server read; that of the web interface is 0077.
- **Retries:** both start again five seconds after a failure, without a limit. A run by hand may still hold the port or the socket of the helper. Exit code 2 means wrong options and stops a service for good.
- Neither needs the other to start. Without the helper nobody can sign in; who is signed in already sees everything and changes nothing. SSH remains. A granted dataset that is missing, such as one on a pool that is imported later, stops neither the helper nor the sign-in ([ADR 0023](../../../docs/decisions/0023-dataset-write-scope.md)).
- **Update:** the socket stays, so nobody else gets the port. The web interface runs on and restarts with the new files. Only the helper stops before they change, so that no new job starts in between. A removal stops the socket first, or a request would start the service again.
- A long [copy of files](../../../docs/decisions/0043-work-on-existing-files.md) would be left unfinished by a stopped helper, with the original read-only. The package refuses update and removal while one runs.

## Grants

```sh
# /etc/default/zino
SERVE_OPTIONS=
HELPER_OPTIONS=--datasets tank/media --datasets "backup/my data" --shares --smb-users
```

The options are those of the [foreground helper](../../../docs/CLI.md#allow-changes). A drop-in would have to repeat the whole command, which an update may change. The interface cannot write this file, so a taken-over web process cannot widen its rights.

## The running system

During the trial `rpool/ROOT`, the running system of the host, was granted by accident. The operator decides what to grant, so the helper refuses nothing for this reason. The review of a change warns instead when it concerns the filesystem mounted at `/`: the dataset itself, one above it or one below it. New snapshots, clones and datasets carry no warning, because they leave the running system as it is.

## Sign-in

1. `serve` runs as an account without a login shell, such as `zino`, and therefore asks the helper. Under any other account it is the [foreground run](../../../docs/decisions/0013-foreground-login.md) and checks only its own password, without a helper.
2. The helper answers this request only if root named such an account with `--user`. A helper started through `sudo` refuses it, so it is no new way to test passwords.
3. The helper looks up the account and its groups anew. An account without a role, an unknown name and the service account itself are refused without asking PAM.
4. For the others it calls `pam_authenticate` and `pam_acct_mgmt` with the service `login`. Wrong password, locked, expired and password change required are the same refusal.
5. A success answers with the name and the role of the account, and nothing else. `serve` keeps them with the session.

The request comes from a process that may be taken over:

- Name and password are limited in length, the password travels as hex, and every buffer of Zino that held it is wiped. Neither appears in a log, an error or a `Debug` output. The journal names an account only if it exists, because people type passwords into the wrong field.
- One attempt at a time. A second one is refused as busy instead of waiting, so sign-ins cannot use up the connections of the helper. Somebody who keeps guessing therefore keeps everybody else out while it lasts, except in the moments between two attempts. In `serve` four more wait for their turn; every further one hears at once that it is busy, and its connection ends, so waiting sign-ins cannot take the connections of those who are signed in. A proxy can [limit the attempts](../../../docs/INSTALL.md#https) of one address; against an account on the host only root can act.
- Every refusal takes two seconds from the start of the attempt, whatever its reason. The random delay of PAM is switched off, because it would tell a refusal by PAM from the others. Nothing is counted or locked, so guessing leaves nothing behind. A PAM module that asks another host for longer than two seconds can still show that an account has a role.
- PAM runs in its own thread. One that hangs blocks further sign-ins, not the storage requests, until the helper restarts.

**Roles.** `serve` enforces them ([ADR 0031](../../../docs/decisions/0031-roles-in-serve.md)). One extractor guards every route that plans or applies a change, so a forged request of a viewer fails there. The same role removes the buttons.

**Open sessions.** The role belongs to the session. Removing somebody from a group, locking or deleting the account takes effect at the next sign-in, at the latest after 15 minutes without activity or 8 hours. `systemctl restart zino` ends every session at once.

## Reaching it

Without further setup: `ssh -L 8080:127.0.0.1:8080 HOST`, then `http://localhost:8080`. For HTTPS, a reverse proxy on the same host, as in the [guide](../../../docs/INSTALL.md#https). `SERVE_OPTIONS=--origin https://nas.example.org` makes Zino accept that name. It ignores every forwarded header.

## Saved history

`serve` writes the ring buffers to `/var/lib/zino/history.json` every hour and when it stops, through a second file and a rename. systemd names the directory in `STATE_DIRECTORY`; without it nothing is written. A file that is damaged or comes from another version is logged and replaced. An update with a new format, or a downgrade, thus loses the history and nothing else.

## Coming from a manual run

Stop both programs, delete `/usr/local/bin/zino` and the sudoers rule, install the package and copy the helper's options into `/etc/default/zino`. Nothing else is stored. If the old `serve` still holds the port, the package installs but the socket fails, with the reason in `systemctl status zino.socket`. Each retry of the web interface tries the socket again, so both start once the port is free.

## Room for what follows

- **Module parameters:** one more option for `HELPER_OPTIONS`. The helper sees the real file system and its children survive a restart, so it can write `/etc/modprobe.d/` and build an initramfs without another service.
- **Schedules:** native timers in `/etc/systemd/system/` that call `zpool`, `sanoid` or `smartctl`, never `zino`. They do not belong to the package and stay after its removal.
