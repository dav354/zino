# Zino

**Zino Is Not an OS.**

Native OpenZFS administration for Linux.

```bash
zino serve
zino serve --read-only
zino status
sudo zino helper
```

> [!WARNING]
> **Design preview for v1.0 — [0.4.0](CHANGELOG.md) is its first release.** The [working preview](#try-the-preview) has one web command, which listens on loopback only. `zino serve --read-only` shows imported pools and native work after a Linux PAM login. **Without `--read-only`, `serve` can control real scrubs and TRIM when you also run `sudo zino helper`, and create filesystems and volumes, take and clone snapshots, change or recursively reset properties, manage encryption keys, and review destructive operations before confirming them by name with `sudo zino helper --datasets DATASET`.** In a terminal, `zino status`, `zino tasks [follow]` and `zino plan` only read the host. Everything else below describes the intended experience. The [Debian package](docs/decisions/0048-debian-package.md) comes with 0.5. See the [baseline specs](openspec/specs/) and the [Debian test lab](tests/vm/README.md).

Manage OpenZFS, SMB and NFS on the Debian server you already run. Keep your configuration files, automation and terminal. Add a single Rust binary when you want a web interface. Remove it when you don't.

[Explore the interface](docs/UX.md) · [Choose a setup](#choose-your-setup) · [Preview the CLI](docs/CLI.md) · [Follow the roadmap](ROADMAP.md)

## Your system is the source of truth

Start a scrub over SSH. Open Zino and see it in the task panel as **External**, with progress, throughput and estimated time remaining. Close the browser. Restart the web service. The scrub keeps running because OpenZFS owns it. When you return, Zino finds it again.

The same principle applies to configuration. A share created by Ansible stays visible but belongs to Ansible. A share you add through Zino lives in a dedicated native fragment. If someone edits that fragment over SSH, you see a conflict and a diff before anything gets overwritten.

No new NAS distribution. No configuration database to keep in sync. No mandatory container, cloud account, telemetry or internet connection.

## Choose your setup

Start with Debian and a working OpenZFS installation. Add only the services you want. These are starting points, not separate editions.

| If you want…                        | Start with…                                                                              | Leave out…                                            |
| ----------------------------------- | ---------------------------------------------------------------------------------------- | ----------------------------------------------------- |
| A second opinion on an existing NAS | **Read-only** foreground mode, local PAM login and an SSH tunnel                         | Service installation, new accounts and storage writes |
| A home file server                  | **Home NAS** with Samba, SMART, snapshots and Apprise                                    | NFS, external identity and remote monitoring          |
| Shared office storage               | **SOHO** with SMB permissions, Windows Previous Versions, OIDC and configuration history | A separate web password store and custom MFA          |
| Storage for a Proxmox cluster       | **NFS** exports, dataset quotas, latency monitoring and scheduled replication            | A hypervisor on the NAS or a dedicated PVE plugin     |
| An isolated network                 | **Offline** with local users, native timers, journald and local Git history              | An identity provider, Git remote and external APIs    |

Mix these choices freely. A storage-only server does not need Samba. Adding SMB later should not change who manages your NFS exports. A server you already configured should not have to pass through a setup wizard.

### Run once or stay installed

```text
zino serve --read-only   Inspect an existing server without provisioning it
zino serve               Run in the foreground with your configuration
apt install ./zino.deb   Install the service, from a release
zino doctor              Explain detected capabilities and problems
zino tasks follow        Watch the same work from your terminal
apt remove zino          Remove the management layer, not your NAS
```

Prefer manual configuration? Supply your own TOML and native service definitions. Prefer a guided setup? Preview the generated files, service account, units and credential references before applying them. The service account runs the process; you sign in with your own identity. **Read-only is enforced in the backend**, not just by hiding buttons.

The planned **Build your NAS** configurator on GitHub Pages generates package instructions and example configuration in your browser. Share a preset, not your secrets. The local wizard understands the same settings and can also inspect the host, detect conflicts and test integrations.

### Bring your own infrastructure

| Choose             | Options for your deployment                                                                                                                                                        |
| ------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Storage            | Manage existing pools or plan new mirrors and RAIDZ layouts. Use inherited properties, workload presets or explicit per-dataset settings.                                          |
| Sharing            | SMB, NFS, both or neither. Keep external shares view-only and manage new shares through Samba includes and `exports.d`.                                                            |
| Identity           | Existing Linux users via PAM, OIDC with your identity provider, or explicitly enable both. Delegate MFA and passkeys to the provider. Scope automation tokens separately.          |
| Network access     | Local browser or SSH tunnel, or your own Caddy, Traefik or nginx reverse proxy for HTTPS.                                                                                          |
| Secrets            | Protected files, systemd credentials or encrypted credentials supplied by your existing provisioning tools.                                                                        |
| Notifications      | Webhooks or Apprise. Route a failed disk immediately, group routine completions and send a recovery notice when the pool is healthy again.                                         |
| Monitoring         | Live ZFS and kernel metrics, SMART, ZED events and journald. Keep the local view or consume the API and event stream from your own tools.                                          |
| History and backup | Keep history off, use a local Git repository or push sanitized configuration to a private remote. Protect actual data separately with snapshots, replication and verified backups. |
| Interface          | Standard or Advanced, light or dark, high contrast, custom palettes and adjustable density. The same permissions and safety checks apply in every view.                            |
| Automation         | Use the CLI, versioned REST API, server-sent events and webhooks. No plugins loaded into the privileged process.                                                                   |

## From the first pool to a busy storage server

**See what the host supports.** Inspect userland and kernel module versions separately. Compare the feature flags on two pools without enabling anything. Follow the storage tree from a degraded pool to the affected VDEV, or from a dataset to the ancestor that supplied its compression setting.

**Choose how much detail to see.** Start with a Media Library preset, expand Advanced in the same dialog, and inspect the native command. Keep inherited values inherited. Before a change, review affected resources, file diffs, reloads and irreversible steps. A stale plan needs a fresh review.

**Stay in context.** Keep tasks, system logs and ZFS events open below the current view. Follow a resilver while checking permissions on another dataset. Investigate a latency spike alongside the jobs and configuration changes that coincided with it.

**Know what can be recovered.** Find space held by snapshots and clones. Restore a file without rolling back a dataset. Compare a working configuration with today's state. See the last successful replication and the last verified restore as two different facts.

## Remove it anytime

The release test is simple: remove Zino, reboot and connect from another machine. Pools, files, native SMB and NFS exports, permissions and native maintenance timers must still work. The web UI, its API and optional Zino-only integrations stop. You do not need a configuration export to keep running your own NAS.

**Beyond 1.0:** dedicated Proxmox storage integration, iSCSI, NVMe/TCP, physical bay mapping, a performance flight recorder, eBPF diagnostics, MCP and additional platform backends are [later candidates](ROADMAP.md), not prerequisites for the first stable release.

## Work on the project today

On `x86_64-linux` or `aarch64-linux`, use Nix with flakes enabled. From the repository root:

```sh
nix develop
just          # list recipes
just fmt      # format and lint in place
just check    # verify formatting, Rust, fixtures and proposals
```

Alternatively, review `.envrc` and run `direnv allow`. Use `nix develop -c just check` for a single run. Nix reads Git-visible files: mark new paths with `git add -N <path>` before checking them.

The default shell includes Cargo, rustc, rust-analyzer, rustfmt, Clippy, nextest, coverage and dependency tools, Git, OpenSpec, just and treefmt. The fixture checks and the guest lab use Python. `nix develop .#lab` adds QEMU, xorriso and Playwright with its browsers; the end-to-end test uses Chromium. Entering either shell does not start a VM or inspect your disks.

### Try the preview

Build with Rust 1.89 or newer and the PAM development files: on Debian 13, `rustc-web`, `cargo-web` and `libpam0g-dev`. Nix is not required. Run it as a non-root user.

```sh
cargo build --locked --release
```

To inspect real pools, run the server on the storage host:

```sh
target/release/zino serve --read-only     # http://127.0.0.1:8080
ssh -L 8080:127.0.0.1:8080 nas            # from another machine; keep the port identical
```

Sign in with that account's Linux password. The page and `GET /api/v1/pools` list each imported pool's name, GUID, health, size, allocated and free space. Pages and `GET /api/v1/inventory` share a reading for two seconds. The pool summary endpoint queries `/usr/sbin/zpool` on each request. The server only accepts requests addressed to `127.0.0.1` or `localhost` on its own port and installs nothing. With `--read-only`, it rejects writes without contacting a helper. Stop it with Ctrl-C. `GET /api/v1/inventory` additionally returns OpenZFS versions, per-pool features, VDEV trees, filesystems and volumes with property sources. Each section reports data or its own error, so a denied query hides nothing else. In the browser, the tree leads from each pool to its VDEVs and feature flags and on to each filesystem or volume, with the reported source of each property. After a failed refresh, the last successful reading stays visible, marked stale with its time. Both API endpoints return it as `stale` next to the error code. It is kept in memory only and discarded when the process stops.

With Samba or an NFS server installed, **Shares** lists every share and export of the host with its access, its state and who defined it: Zino, OpenZFS or a file of yours. The **Sharing** tab shows those of one filesystem. With [`--shares`](docs/CLI.md#nfs-exports), the helper changes SMB shares, NFS exports and who may use their files. **Accounts** shows people, groups and SMB passwords.

Open a filesystem or volume to see its **Snapshots** with full names, creation times and the space each one holds alone. **Refresh** reads them again without a helper, even in read-only mode. If the listing fails, the page shows an error instead of an empty list.

With JavaScript, the dashboard's **Host load** section shows ARC size and target, CPU busy, CPU, memory and I/O pressure, and throughput per network interface and disk. It updates every 2 seconds. Rates show as unknown until two readings exist. Loopback, partitions and removable drives are omitted, and zvols are marked. Each source reports its own error. `serve` samples for as long as it runs and keeps up to a month of averages and peaks in memory; a restart starts over ([ADR 0037](docs/decisions/0037-metric-history.md)).

On the **Settings** page, **Theme** offers System, Light, Dark and 14 built-in palettes, among them Nord, Dracula, Gruvbox, Rosé Pine, GitHub, Catppuccin, Solarized, Tokyo Night and One Dark. It applies to the current browser tab and needs JavaScript; otherwise the system appearance applies. Palettes keep their original colors ([ADR 0021](docs/decisions/0021-built-in-palettes.md)); choose System, Light or Dark for the strongest contrast. Theme files are planned for 0.7.

The **Tasks** panel follows scrubs, resilvers and TRIM across pages. Drag the top edge or focus it and use ↑/↓ to resize. Its bar hides the rows but keeps the connection status visible. The tab remembers the height and collapsed state when browser storage is available. Closing the browser or stopping `serve` leaves work running. Sign in again after a restart.

To control maintenance, run `serve` without `--read-only` and start the [foreground helper](docs/CLI.md#control-scrubs-and-trim) as the same user through `sudo` in a second terminal. Start it with `--datasets DATASET` to also [create filesystems or volumes, take snapshots, change properties and manage encryption keys](docs/CLI.md#snapshots-and-dataset-properties) in that subtree. On a filesystem page, **Create dataset** opens the form: choose a preset and clear any unwanted overrides in **Advanced**. Click a property in the table to change it, alone or together with others. The review lists the overrides a recursive reset would remove. For a new encrypted filesystem, check **Encrypt with a new passphrase** and enter it at Apply. On an existing encryption root, use **More**. Select a snapshot under **Snapshots**: **Compare** shows changed paths between two snapshots or between a snapshot and the live filesystem, without an Apply step. **Restore a file** copies a regular file from a snapshot to a new name after review and verifies it before publishing. On the pool page, choose **Start scrub** or **Start TRIM**. Review the pool, current state and native command before choosing **Apply**. Use the pool page or the active task row to pause, resume or stop work. These forms also work without JavaScript.

Choose **Show earlier events** below the tasks to read recent ZED and systemd entries without leaving the selected page. Without JavaScript, reload for current tasks and use **Full history**. Reading the system journal exposes more than ZFS logs to the account; live tasks need no journal access. See the [preview API](docs/API.md).

A failed pool query reports an error instead of an empty host. If access is denied, check the invoking account's access to `/dev/zfs`. The explorer does not retry as root.

Over SSH, the same reads work without the server:

```sh
target/release/zino status         # versions, pool health and space in exact bytes
target/release/zino tasks          # scrubs, resilvers and TRIM, then recent journal entries
target/release/zino tasks follow   # report changes until Ctrl-C
target/release/zino plan set tank/media compression=zstd   # preview only, as in the browser
```

They run as your account, refuse root and print journal limitations on stderr. `status` and `tasks` exit 1 if the pool or task reading fails and 0 for any successful reading, including a degraded pool or none at all. `follow` keeps reporting through failures and marks progress stale until the next reading. Journal entries are recent context, not a complete log. `plan` previews a scrub, TRIM, snapshot or property change without applying it and exits 3 if the change is not possible. See the [CLI guide](docs/CLI.md#check-a-host-from-a-terminal).

`cargo test --locked --workspace` runs without PAM or ZFS. [`tests/vm/capture.py e2e`](tests/vm/README.md) checks the preview end to end in a Debian guest.

#### Tested environment and limits

The preview has been tested on x86_64 Debian 13 with kernel 6.12, OpenZFS 2.3.9 from `contrib` and the default PAM stack, and on Ubuntu 26.04 and Proxmox VE 9. Other releases may work. Zino checks each query on its own and reports unsupported output instead of guessing. The [guest lab](tests/vm/README.md#browser-scenarios) lists what was tested.

- **Sign-in:** only the account running Zino, through the existing `login` PAM service. Root is refused. Stacks that prompt for more than a password deny every attempt. Sessions live in memory and expire after 15 minutes idle or 8 hours total. With JavaScript, a visible task panel sends a keepalive every five minutes. Lock unattended screens.
- **Network:** plain HTTP on `127.0.0.1` only. Use an SSH tunnel, or a reverse proxy with HTTPS on the same host and `--origin`.
- **Storage:** the only writes are scrub and TRIM controls and, inside an explicit `--datasets` grant, filesystem and volume creation, snapshot creation and cloning, changes to `compression`, `atime`, `recordsize`, `sync`, quotas and `reservation`, rewriting existing files or copying them to a new record size, destruction, rollback, verified single-file restores and encryption key changes. Recursive resets cover `compression`, `atime`, `recordsize` and `sync`. Destruction of leaf datasets or snapshots and rollback require typed confirmation. The grant root cannot be destroyed or rolled back. Pool layout, feature flags and other properties are read-only. `--shares` adds SMB shares, NFS exports and file permissions, `--smb-users` SMB passwords, and `--accounts` new accounts and groups.

## Read the plan

| Question                                              | Document                                                                                |
| ----------------------------------------------------- | --------------------------------------------------------------------------------------- |
| Who is this for, and what stays outside the product?  | [Vision](VISION.md)                                                                     |
| What belongs in each release, including later ideas?  | [Roadmap](ROADMAP.md)                                                                   |
| What should an administrator be able to do?           | [Feature catalogue](docs/FEATURES.md)                                                   |
| How should the interface behave?                      | [UX and design](docs/UX.md)                                                             |
| What would a manual run or systemd install look like? | [CLI guide](docs/CLI.md), [planned install](docs/FEATURES.md#commands-and-installation) |
| What runs with privileges, and who owns state?        | [Architecture and decision index](ARCHITECTURE.md)                                      |
| Which libraries and native interfaces are planned?    | [Technology choices](ARCHITECTURE.md#technology-choices)                                |
| How do clients and alerts fit together?               | [Integrations](docs/FEATURES.md#integrations)                                           |
| How do we work, commit and version changes?           | [Contributor and agent rules](AGENTS.md)                                                |

The [baseline specs](openspec/specs/) describe the reviewed explorer, including [task observation](openspec/specs/task-observation/spec.md) and [live updates](openspec/specs/live-updates/spec.md). New work starts as a change under `openspec/changes/`.

Zino is licensed under [AGPL-3.0-or-later](LICENSE).
