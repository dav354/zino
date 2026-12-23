# CLI and deployment modes

**Mostly a design mock-up.** The unreleased [preview](../README.md#try-the-preview) implements `zino serve [--read-only] [--port PORT]`, `zino status`, `zino tasks`, `zino tasks follow`, `zino plan` and `sudo zino helper [--read-only | --datasets DATASET]`. Only the helper runs as root. The port defaults to 8080 and accepts a single decimal value from 1 to 65535. The monitoring commands take no options. Nothing reads a configuration file. Other commands are proposals.

## Try, run or install

```text
$ zino --help
Usage: zino <command>

  serve [--read-only]  Run the web interface in the foreground
  setup                Review local configuration choices and a setup plan
  install              Review and install the systemd service
  uninstall            Remove the management service, keep native storage
  helper [--read-only | --datasets DATASET]
                       Handle scrub and TRIM requests for the invoking account,
                       and with --datasets reviewed dataset changes in DATASET

  doctor               Check capabilities and explain missing prerequisites
  status               Summarize the current host and pools
  tasks                List current and recent work
  tasks follow         Follow task progress and logs
  auth                 Inspect authentication, test OIDC or initiate recovery
  notify               Submit a notification from a script or service
  recovery             Review a recovery export for selective restoration
  mcp                  Start the optional, separately authorized MCP adapter
```

The original CLI sketch used `install` for the systemd path. A separate `setup` entry point is a proposal for people who want a configuration but no installer. It could also be an interactive step of `install`. There is no need for a second daemon implementation: systemd supervises the same foreground `serve` process.

### 1. Run manually on an existing machine

```text
$ ./zino serve --read-only
Mode       foreground · read-only
Listen     http://127.0.0.1:8080
Login      alice via PAM (service login)
Install    none
```

Run under an existing unprivileged account. Open the loopback address locally or use an SSH tunnel; a tunnel does not replace PAM login. Never expose a plaintext login form on the LAN. Stop the foreground process to end the UI and its sessions. Close the tunnel as well: another account on the host could now take the port and show a copied sign-in page. With `--read-only`, the server hides maintenance controls and rejects writes even if the helper is running.

Follow scrubs, resilvers and TRIM in the browser. History needs permission to read the system journal (for example via `systemd-journal` on Debian). That group grants broad log access. If the account lacks it, live progress still works. After an administrator changes group membership, start a new login session and restart `serve` to pick up the change.

#### Control scrubs and TRIM

Use the same trusted, root-owned build in both terminals. Start the server as your regular account. In another terminal on the same host, start the helper through `sudo` from that account:

```sh
/usr/local/bin/zino serve                  # terminal 1
sudo /usr/local/bin/zino helper            # terminal 2
```

Check the account and UID printed by the helper. While it runs, **any process under that UID** can request the allowed operations on imported pools. The browser requires sign-in and review; the helper checks the local peer and native state, not the browser session. Prefer a narrow sudoers rule like this one for `alice`, with a binary and parent directories that `alice` cannot replace:

```sudoers
alice ALL=(root) /usr/local/bin/zino helper, /usr/local/bin/zino helper --read-only
```

Do not grant `ALL` commands or `SETENV` for this purpose. They can let the caller override `SUDO_UID` ([ADR 0022](decisions/0022-foreground-helper.md)). Never run the web server with `sudo`.

Choose a pool and **Start scrub** or **Start TRIM**. The preview shows the native command and observed state. **Apply** works once, in the same session, for two minutes. If the pool or work changes first, review the current state before trying again. A change over SSH can still race the final native command. If the reply is lost, check **Tasks** or `zpool status -t` before retrying.

Use the active task row or the pool page to pause or stop a scrub, suspend or cancel a TRIM, or resume either. If a pool lists data errors, **Scrub damaged files** reads only the affected blocks again. The task panel still labels work without a matching unit **External**; it cannot identify who started it. `sudo /usr/local/bin/zino helper --read-only` answers the server and reads SMART values but refuses changes. Stop the helper with Ctrl-C to remove its socket. Reading still works, and native work continues. A change that is still running also finishes. Until it does, every helper on the host refuses further changes as busy, even after a restart.

#### Snapshots and dataset properties

The plain `helper` command never changes datasets. Name one existing filesystem or volume to allow creation, snapshots, clones, property changes, destruction, rollback, comparison, file restore, work on existing files and encryption key changes in that subtree, in addition to scrub and TRIM:

```sh
sudo /usr/local/bin/zino helper --datasets tank/media   # terminal 2
```

The helper prints the dataset with its GUID and its pool's GUID. It refuses to start for a missing or invalid name. Add each grant to sudoers literally, never with a wildcard ([ADR 0023](decisions/0023-dataset-write-scope.md)):

```sudoers
alice ALL=(root) /usr/local/bin/zino helper --datasets tank/media
```

A pool name grants its whole dataset tree. Siblings such as `tank/media-old` are outside `tank/media`. A rename or a new dataset under the same name ends the grant; restart the helper to resolve the name again. To choose another subtree, restart the helper with a different `--datasets`. The grant limits which datasets change, not space: snapshots and reservations still use pool capacity.

A dataset page offers these actions, or says why one is unavailable. **Create dataset** and **Take snapshot** are buttons, **More** holds the rest. Select a snapshot under **Snapshots** for everything that starts from one.

- **Take snapshot** names every snapshot to create. **Include descendants** adds one per descendant, created atomically by one `zfs snapshot` with the explicit list. A name already taken on any of them gets no plan.
- **Properties**: click `compression`, `atime`, `recordsize`, `sync`, `quota` or `reservation` in the table. Inherit or set a value; sizes accept units such as `1.5T`, and `none` clears a limit. From OpenZFS 2.4, filesystems also offer default quotas for users and groups. **Change more properties** adds further changes to the same review. Apply runs one command after another and stops at the first failure. Volumes offer only `compression`, `sync` and `reservation`. `sync=disabled` can lose writes that programs were told are safe; the review says so. If descendants override a value, the form can also drop those overrides with one `zfs inherit -r`.
- **Create dataset** on a filesystem: enter one name, not a path. Presets propose values, which **Advanced** lets you edit or clear. Empty fields use inheritance or native defaults. A VM volume requires a size and reserves pool space.
- **Compare**: choose a second snapshot or the live dataset of a mounted filesystem. The helper lists changes with paths relative to that filesystem. OpenZFS uses a temporary snapshot for a live comparison and removes it when the command ends. The result reports the total and shows at most 1,000 entries within 256 KiB.
- **Restore a file**: enter the file path relative to the snapshot and a new filename for the same live directory. Review the size, available space and attributes. The helper verifies contents and metadata before the name appears. It never replaces an existing entry and refuses symlinks, mount crossings, setuid or setgid files, files over 1 GiB, and target directories your account could not write to itself. Extended attributes, ACLs and sparse regions are not preserved.
- **Clone**: enter the full name of a new dataset below a filesystem in the same grant. The clone is writable and keeps its origin snapshot from being removed. If `feature@livelist` is enabled on the pool, cloning activates it and can affect read-write import on older OpenZFS versions.
- **Destroy** a dataset or snapshot, or **Roll back** to a snapshot: review and type the full name before **Apply**. Dataset destruction is limited to leaves and removes their snapshots. Snapshot destruction can include snapshots with the same short name below that dataset. Rollback discards later writes and lists newer snapshots it would remove. It never removes clones. The grant root cannot be destroyed or rolled back. Holds, dependent clones, deferred clone origins and at-risk replication bookmarks block the relevant operation. Avoid concurrent SSH changes to the same datasets while applying a plan.
- **Encrypt with a new passphrase** on a filesystem creation form starts a separate encryption root. **Load key**, **Unload key** and **Change key** appear on that root. Enter a new passphrase twice at Apply, or an existing passphrase once to unlock. A dataset configured with a local key file uses only that file, and its key is changed outside Zino; see [ADR 0026](decisions/0026-encryption-key-input.md) for the file checks and mount behavior. A busy filesystem stays unlocked. Check both the mount and key status before retrying a partial or unverified operation. Keep an independent copy of the key; Zino cannot recover it.

Creation, cloning, destruction, rollback, comparison, file restore, recursive reset, work on existing files and encryption key changes are browser-only for now. Zino never enables a pool feature or retries. It refuses received or temporary values instead of guessing their outcome. **Apply** works once, in the same session, for two minutes, and stops if any related value or source changed. Clearing a limit with `none` leaves a local `0`, not the default.

### 2. Check a host from a terminal

```text
$ zino status
OpenZFS tools   zfs-2.3.9-0+deb13u1
OpenZFS module  zfs-kmod-2.3.9-0+deb13u1
Observed        2026-12-19T20:45:00Z

tank
  guid       5381206763181087289
  health     ONLINE
  size       960.0 MiB (1006632960 bytes)
  ...

$ zino tasks follow
Tasks observed 2026-12-19T20:45:02Z

scrub-5381206763181087289-1797626685
  pool       tank
  kind       scrub
  state      running
  origin     external
  actor      unknown
  ...
2026-12-19T20:45:10Z  scrub-5381206763181087289-1797626685  running -> paused
```

These commands read the host directly under your own account, as [ADR 0019](decisions/0019-local-monitoring-cli.md) decides. They need no running `serve`, no PAM prompt and no listener. Task IDs match the browser and API. Host text is escaped so it cannot send terminal controls. Diagnostics go to stderr.

| Exit | Meaning                                                                                                          |
| ---- | ---------------------------------------------------------------------------------------------------------------- |
| 0    | The required reading succeeded, including an empty or degraded host. `follow` also exits 0 on Ctrl-C or SIGTERM. |
| 1    | The pool or task reading failed, root ran the command or output could not be written.                            |
| 2    | Unknown command or options, checked before any query.                                                            |

`tasks` adds up to 20 recent ZED and unit entries when the account can read the system journal. `follow` reads them again only when a task starts, changes state or disappears and prints entries it has not shown. A burst of journal lines can still be missed or appear late, so treat them as context, not a log. Each `follow` process samples on its own, every 2 seconds during work and every 10 seconds otherwise. A closed pipe, as with `| head`, ends output quietly. No monitoring command starts, pauses or stops work; interrupting `follow` leaves the scrub running.

#### Preview a change

```text
$ zino plan inherit tank/media compression
Review: inherit compression on tank/media

Effect
  tank/media: zstd (Local) → lz4 (Inherited from tank)
  tank/media/photos: zstd (Inherited from tank/media), follows the change

Only data written afterwards uses the new compression; existing blocks are not recompressed.

Native command
  /usr/sbin/zfs inherit -- compression tank/media

Apply it in the browser while `sudo zino helper --datasets tank/media` or a wider grant runs. zino plan never applies.
```

`plan` builds the same preview as the browser from the same readings, as your account, and refuses the same inputs with the same reasons. It never contacts the helper, stores a plan or changes the host, so it cannot tell which helper runs. Forms:

```text
zino plan scrub start|errors|pause|stop POOL
zino plan trim start|suspend|cancel POOL
zino plan snapshot DATASET@NAME [--recursive]
zino plan set DATASET PROPERTY=VALUE
zino plan inherit DATASET PROPERTY
```

Exit 0 means the change is possible now, 1 that a reading failed or root ran it, 2 a usage error and 3 a refusal. A refusal prints its reason on stderr and, where the browser shows one, the observed state on stdout. Apply from the terminal is not planned for 0.3.

### 3. Prepare configuration without taking over the host

```text
$ zino setup
Deployment       Foreground / systemd
Web login        Existing PAM accounts / OIDC / both
Allowed users    Select existing accounts or groups
Service account  Reuse / create a non-login account (systemd only)
Secrets          Existing protected files / systemd credentials
Next             Preview / save configuration / cancel
```

The local wizard is optional. A person using Ansible or a text editor can provide the same settings manually. Choose which existing users or groups may sign in and their roles. Creating a human Linux account is a separate, explicit administration action, never a side effect of choosing a login provider. Inspect existing files, show conflicts and validate the plan before saving. Saving a configuration alone does not enable a service.

### 4. Install a persistent service

```text
$ zino install
Proposed changes on nas01
  + create non-login service account zino
  + write /etc/zino/config.toml
  + write /etc/systemd/system/zino.service
  + attach selected credentials using LoadCredential=
  = reuse operator-selected PAM accounts for web login
  = leave pools, shares and maintenance timers unchanged
Apply these changes? [y/N]
```

Review the plan with administrative privileges. A pre-existing account or unit is not automatically owned by the installer. Re-running an unchanged installation should have an empty diff. Add `zino-helper.service` only when required by the [privilege model](decisions/0004-privilege-separation.md).

Illustrative unit fragment for a deployment with OIDC enabled:

```ini
[Service]
User=zino
ExecStart=/usr/local/bin/zino serve --read-only
LoadCredential=oidc-secret:/etc/zino/secrets/oidc-client-secret
```

Omit `LoadCredential=oidc-secret:…` for a PAM-only installation. Choose web login identities separately from `User=` as described in [ADR 0009](decisions/0009-oidc-authentication.md).

Source secrets can be root-owned `0600` files below a `0700` directory. These permissions are not encryption. Resolve `credential:oidc-secret` from the service's `$CREDENTIALS_DIRECTORY`, not the original file. Evaluate `LoadCredentialEncrypted=` with a recovery plan for machine-bound material. Never pass secret values on a command line. Supply credentials only to services that use them.

### 5. Remove the management layer

```text
$ zino uninstall
Remove   managed web and helper units, sockets and service registration
Review   owned service account, private configuration, credentials and history
Keep     users, pools, datasets, shares, native drop-ins and maintenance timers
```

Preview ownership and dependencies. Preserve externally provisioned accounts, secrets and files. Separate stopping the service from purging private state. Verify access from another machine after removal and reboot.

## Inspect and troubleshoot

```text
$ zino doctor
Host                 Debian 13 · systemd
OpenZFS userspace    2.3.x
OpenZFS module       2.3.x
JSON probes          pool status: yes · pool list: yes · dataset get: denied
Pool tank            feature@large_blocks: active
Pool backup          feature@large_blocks: disabled
Samba                smbd.service · external configuration
NFS                  not installed · optional
Tracing              bpftrace unavailable · optional
```

Use `doctor` to explain [probe results](../ARCHITECTURE.md#zfs-capabilities-host-support-is-not-pool-state). `status` and `tasks follow` already work [locally](#2-check-a-host-from-a-terminal).

```text
$ zino auth status
$ zino auth oidc test
$ zino auth recovery --ttl 15m
$ zino notify --event pool.degraded --pool tank
$ zino notify --stdin < event.json
$ zino notify --severity warning --title Backup --message "Remote server unavailable"
$ zino recovery import nas01-backup.tar.zst
```

The recovery command under `auth` would require an authorized local administrator, expire and leave an audit entry. It is not an automatic PAM fallback when the IdP is down. `recovery import` concerns configuration, starts with a plan and never restores deleted data from Git. `notify` can work without a running web UI if the binary and configuration remain installed.

## Future developer commands

These are proposed recipe names, not product commands. Today `just` lists `fmt`, `check`, `audit`, `cov`, `mutants` and `firefox`. Add recipes only alongside their implementation:

- `just dev`, `just test`, `just lint` for the workspace.
- `just vm-up`, `just vm-ssh`, `just vm-reset`, `just vm-down` for disposable guests.
- `just test-zfs`, `just test-smb`, `just test-nfs`, `just test-replication`, `just test-e2e` and `just test-all` for scenarios.
- `just test-vm debian` and `just test-all-distros` for the platform matrix.
- `just build-release` and `just build-deb` for artifacts; consider `nix run .#testlab` once that target works.

## Configuration layout under consideration

```text
/etc/zino/
  config.toml
  config.d/         ordered overrides, e.g. 10-server.toml and 90-local.toml
  themes/           color tokens
  notifications.d/  destinations and routing
  templates/        message templates
  secrets/          protected source files, never part of a history export
```

Define deterministic precedence, schema validation and which changes can reload before relying on overrides. See [static configurator and local setup](INTEGRATIONS.md#static-configurator-and-local-setup) for the two configuration workflows.
