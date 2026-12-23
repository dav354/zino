# CLI and deployment modes

**Mostly a design mock-up.** The unreleased [preview](../README.md#try-the-preview) implements `zfsui demo [--port PORT]`, `zfsui serve [--read-only] [--port PORT]`, `zfsui status`, `zfsui tasks`, `zfsui tasks follow`, `zfsui plan` and `sudo zfsui helper [--read-only | --datasets DATASET]`. Only the helper runs as root. The port defaults to 8080 and accepts a single decimal value from 1 to 65535. The monitoring commands take no options. Nothing reads a configuration file. Other commands are proposals.

## Try, run or install

```text
$ zfsui --help
Usage: zfsui <command>

  demo                 Explore synthetic data without accessing the host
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

### 1. Explore without a NAS

```text
$ ./zfsui demo
Mode       demo · synthetic pools · no host access · simulated changes
Listen     http://127.0.0.1:8080
Login      none
Install    none
```

Open the printed address to see two built-in pools, a simulated scrub and sample history without signing in. The page labels them as demo data and `GET /api/v1/pools` returns `source: "demo"` and `observed_at: null`. Stop the demo with Ctrl-C. To inspect real pools, start `serve` separately.

### 2. Run manually on an existing machine

```text
$ ./zfsui serve --read-only
Mode       foreground · read-only
Listen     http://127.0.0.1:8080
Login      alice via PAM (service login)
Install    none
```

Run under an existing unprivileged account. Open the loopback address locally or use an SSH tunnel; a tunnel does not replace PAM login. Never expose a plaintext login form on the LAN. Stop the foreground process to end the UI and its sessions. With `--read-only`, the server hides maintenance controls and rejects writes even if the helper is running.

Follow scrubs, resilvers and TRIM in the browser. History needs permission to read the system journal (for example via `systemd-journal` on Debian). That group grants broad log access. If the account lacks it, live progress still works. After an administrator changes group membership, start a new login session and restart `serve` to pick up the change.

#### Control scrubs and TRIM

Use the same trusted, root-owned build in both terminals. Start the server as your regular account. In another terminal on the same host, start the helper through `sudo` from that account:

```sh
/usr/local/bin/zfsui serve                  # terminal 1
sudo /usr/local/bin/zfsui helper            # terminal 2
```

Check the account and UID printed by the helper. While it runs, **any process under that UID** can request the allowed operations on imported pools. The browser requires sign-in and review; the helper checks the local peer and native state, not the browser session. Prefer a narrow sudoers rule like this one for `alice`, with a binary and parent directories that `alice` cannot replace:

```sudoers
alice ALL=(root) /usr/local/bin/zfsui helper, /usr/local/bin/zfsui helper --read-only
```

Do not grant `ALL` commands or `SETENV` for this purpose. They can let the caller override `SUDO_UID` ([ADR 0022](decisions/0022-foreground-helper.md)). Never run the web server with `sudo`.

Choose a pool and **Start scrub** or **Start TRIM**. The preview shows the native command and observed state. **Apply** works once, in the same session, for two minutes. If the pool or work changes first, review the current state before trying again. A change over SSH can still race the final native command. If the reply is lost, check **Tasks** or `zpool status -t` before retrying.

Use the active task row or the pool page to pause or stop a scrub, suspend or cancel a TRIM, or resume either. The task panel still labels work without a matching unit **External**; it cannot identify who started it. `sudo /usr/local/bin/zfsui helper --read-only` answers the server but refuses operations. Stop the helper with Ctrl-C to remove its socket. Reading still works, and native work continues. A change that is still running also finishes. Until it does, every helper on the host refuses further changes as busy, even after a restart.

#### Snapshots and dataset properties

The plain `helper` command never changes datasets. Name one existing filesystem or volume to allow creation, snapshots, clones, property changes, destruction, rollback, comparison, file restore and encryption key changes in that subtree, in addition to scrub and TRIM:

```sh
sudo /usr/local/bin/zfsui helper --datasets tank/media   # terminal 2
```

The helper prints the dataset with its GUID and its pool's GUID. It refuses to start for a missing or invalid name. Add each grant to sudoers literally, never with a wildcard ([ADR 0023](decisions/0023-dataset-write-scope.md)):

```sudoers
alice ALL=(root) /usr/local/bin/zfsui helper --datasets tank/media
```

A pool name grants its whole dataset tree. Siblings such as `tank/media-old` are outside `tank/media`. A rename or a new dataset under the same name ends the grant; restart the helper to resolve the name again. To choose another subtree, restart the helper with a different `--datasets`. The grant limits which datasets change, not space: snapshots and reservations still use pool capacity.

A dataset page offers these actions in its toolbar and tabs, or says why one is unavailable:

- **Compare snapshots**: on a mounted filesystem, choose an older snapshot, then a newer one or the live dataset. The helper lists changes with paths relative to that filesystem. OpenZFS uses a temporary snapshot for a live comparison and removes it when the command ends. The comparison issues no Apply plan. The result reports the total and shows at most 1,000 entries within 256 KiB.
- **Preview file restore**: choose a snapshot on a granted mounted filesystem, enter the file path relative to the snapshot, and choose a new filename in the same live directory. Review the size, available space and attributes. The helper verifies contents and metadata before the name appears. It never replaces an existing entry and refuses symlinks, mount crossings, setuid or setgid files, files over 1 GiB, and target directories your account could not write to itself. Extended attributes, ACLs and sparse regions are not preserved.

- **Preview clone**: select a snapshot and enter the full name of a new dataset below a filesystem in the same grant. The clone is writable and keeps its origin snapshot from being removed. The helper checks the origin after creation. If `feature@livelist` is enabled on the pool, cloning activates it and can affect read-write import on older OpenZFS versions.
- **Preview snapshot** names every snapshot to create. **Include descendants** adds one per descendant, created atomically by one `zfs snapshot` with the explicit list. A name already taken on any of them gets no plan.
- **Preview set** or **Preview inherit** for `compression` (`off`, `on`, `lz4`, `zstd`), `atime` (`on`, `off`) and `recordsize` (a power of two from 512 to 1048576 bytes), or **Preview set** for `quota` and `reservation` in bytes or `none`. Volumes offer only `compression` and `reservation`. The preview shows the value and source before and after, which descendants follow, the effect on existing data or space, and the native command.
- **Preview reset including descendants** removes local `compression`, `atime` or `recordsize` overrides on the selected dataset and its descendants. Check each resulting value and source before applying. This runs one `zfs inherit -r`.
- **Create dataset** on a filesystem: enter one name, not a path. General and Documents propose no overrides. Media proposes `atime=off` and a 1 MiB record size, Backups proposes `compression=zstd`. VM volume requires a size in bytes and proposes a 16 KiB block size. The volume reserves pool space. In **Advanced**, edit or clear proposed values before **Preview creation**. Empty fields use inheritance or native defaults. The preset name and version appear in the review only.
- **Destroy** a dataset, or destroy or roll back to a snapshot in **Snapshots**: review and type the full dataset or snapshot name before **Apply**. Dataset destruction is limited to leaves and removes their snapshots. Snapshot destruction can include snapshots with the same short name below that dataset. Rollback discards later writes and lists newer snapshots it would remove. It never removes clones. The grant root cannot be destroyed or rolled back. Holds, dependent clones, deferred clone origins and at-risk replication bookmarks block the relevant operation. Avoid concurrent SSH changes to the same datasets while applying a plan.

- **Encrypt with a new passphrase** on a filesystem creation form starts a separate encryption root. In the **Encryption** tab of a root, review loading, unloading or changing its key. Enter a new passphrase twice at Apply, or an existing passphrase once to unlock. A dataset configured with a local key file uses only that file, and its key is changed outside zfsui; see [ADR 0026](decisions/0026-encryption-key-input.md) for the file checks and mount behavior. A busy filesystem stays unlocked. Check both the mount and key status before retrying a partial or unverified operation. Keep an independent copy of the key; zfsui cannot recover it.

Creation, cloning, destruction, rollback, recursive reset and encryption key changes are browser-only for now. zfsui never enables a pool feature or retries. It refuses received or temporary values instead of guessing their outcome. **Apply** works once, in the same session, for two minutes, and stops if any related value or source changed. Clearing a limit with `none` leaves a local `0`, not the default.

### 3. Check a host from a terminal

```text
$ zfsui status
OpenZFS tools   zfs-2.3.9-0+deb13u1
OpenZFS module  zfs-kmod-2.3.9-0+deb13u1
Observed        2026-12-19T20:45:00Z

tank
  guid       5381206763181087289
  health     ONLINE
  size       960.0 MiB (1006632960 bytes)
  ...

$ zfsui tasks follow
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
$ zfsui plan inherit tank/media compression
Review: inherit compression on tank/media

Effect
  tank/media: zstd (Local) → lz4 (Inherited from tank)
  tank/media/photos: zstd (Inherited from tank/media), follows the change

Only data written afterwards uses the new compression; existing blocks are not recompressed.

Native command
  /usr/sbin/zfs inherit -- compression tank/media

Apply it in the browser while `sudo zfsui helper --datasets tank/media` or a wider grant runs. zfsui plan never applies.
```

`plan` builds the same preview as the browser from the same readings, as your account, and refuses the same inputs with the same reasons. It never contacts the helper, stores a plan or changes the host, so it cannot tell which helper runs. Forms:

```text
zfsui plan scrub start|pause|stop POOL
zfsui plan trim start|suspend|cancel POOL
zfsui plan snapshot DATASET@NAME [--recursive]
zfsui plan set DATASET PROPERTY=VALUE
zfsui plan inherit DATASET PROPERTY
```

Exit 0 means the change is possible now, 1 that a reading failed or root ran it, 2 a usage error and 3 a refusal. A refusal prints its reason on stderr and, where the browser shows one, the observed state on stdout. Apply from the terminal is not planned for 0.3.

### 4. Prepare configuration without taking over the host

```text
$ zfsui setup
Deployment       Foreground / systemd
Web login        Existing PAM accounts / OIDC / both
Allowed users    Select existing accounts or groups
Service account  Reuse / create a non-login account (systemd only)
Secrets          Existing protected files / systemd credentials
Next             Preview / save configuration / cancel
```

The local wizard is optional. A person using Ansible or a text editor can provide the same settings manually. Choose which existing users or groups may sign in and their roles. Creating a human Linux account is a separate, explicit administration action, never a side effect of choosing a login provider. Inspect existing files, show conflicts and validate the plan before saving. Saving a configuration alone does not enable a service.

### 5. Install a persistent service

```text
$ zfsui install
Proposed changes on nas01
  + create non-login service account zfsui
  + write /etc/zfsui/config.toml
  + write /etc/systemd/system/zfsui.service
  + attach selected credentials using LoadCredential=
  = reuse operator-selected PAM accounts for web login
  = leave pools, shares and maintenance timers unchanged
Apply these changes? [y/N]
```

Review the plan with administrative privileges. A pre-existing account or unit is not automatically owned by the installer. Re-running an unchanged installation should have an empty diff. Add `zfsui-helper.service` only when required by the [privilege model](decisions/0004-privilege-separation.md).

Illustrative unit fragment for a deployment with OIDC enabled:

```ini
[Service]
User=zfsui
ExecStart=/usr/local/bin/zfsui serve --read-only
LoadCredential=oidc-secret:/etc/zfsui/secrets/oidc-client-secret
```

Omit `LoadCredential=oidc-secret:…` for a PAM-only installation. Choose web login identities separately from `User=` as described in [ADR 0009](decisions/0009-oidc-authentication.md).

Source secrets can be root-owned `0600` files below a `0700` directory. These permissions are not encryption. Resolve `credential:oidc-secret` from the service's `$CREDENTIALS_DIRECTORY`, not the original file. Evaluate `LoadCredentialEncrypted=` with a recovery plan for machine-bound material. Never pass secret values on a command line. Supply credentials only to services that use them.

### 6. Remove the management layer

```text
$ zfsui uninstall
Remove   managed web and helper units, sockets and service registration
Review   owned service account, private configuration, credentials and history
Keep     users, pools, datasets, shares, native drop-ins and maintenance timers
```

Preview ownership and dependencies. Preserve externally provisioned accounts, secrets and files. Separate stopping the service from purging private state. Verify access from another machine after removal and reboot.

## Inspect and troubleshoot

```text
$ zfsui doctor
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

Use `doctor` to explain [probe results](../ARCHITECTURE.md#zfs-capabilities-host-support-is-not-pool-state). `status` and `tasks follow` already work [locally](#3-check-a-host-from-a-terminal).

```text
$ zfsui auth status
$ zfsui auth oidc test
$ zfsui auth recovery --ttl 15m
$ zfsui notify --event pool.degraded --pool tank
$ zfsui notify --stdin < event.json
$ zfsui notify --severity warning --title Backup --message "Remote server unavailable"
$ zfsui recovery import nas01-backup.tar.zst
```

The recovery command under `auth` would require an authorized local administrator, expire and leave an audit entry. It is not an automatic PAM fallback when the IdP is down. `recovery import` concerns configuration, starts with a plan and never restores deleted data from Git. `notify` can work without a running web UI if the binary and configuration remain installed.

## Future developer commands

These are proposed recipe names, not product commands. Today `just` lists only `fmt` and `check`. Add recipes only alongside their implementation:

- `just dev`, `just demo`, `just test`, `just lint` for the workspace.
- `just vm-up`, `just vm-ssh`, `just vm-reset`, `just vm-down` for disposable guests.
- `just test-zfs`, `just test-smb`, `just test-nfs`, `just test-replication`, `just test-e2e` and `just test-all` for scenarios.
- `just test-vm debian` and `just test-all-distros` for the platform matrix.
- `just build-release` and `just build-deb` for artifacts; consider `nix run .#demo` and `nix run .#testlab` once those targets work.

## Configuration layout under consideration

```text
/etc/zfsui/
  config.toml
  config.d/         ordered overrides, e.g. 10-server.toml and 90-local.toml
  themes/           color tokens
  notifications.d/  destinations and routing
  templates/        message templates
  secrets/          protected source files, never part of a history export
```

Define deterministic precedence, schema validation and which changes can reload before relying on overrides. See [static configurator and local setup](INTEGRATIONS.md#static-configurator-and-local-setup) for the two configuration workflows.
