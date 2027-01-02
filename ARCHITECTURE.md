# Architecture

This document describes the intended system. The [working preview](README.md#try-the-preview) has the web server `serve`, local monitoring commands and a [foreground helper](docs/decisions/0022-foreground-helper.md) for scrub, TRIM and, within a grant, datasets, shares and accounts, and for module parameters. The [Debian test lab](tests/vm/README.md) supplies fixtures for the inventory readers. Accepted ADRs set design constraints; proposed ADRs still need review. Candidate libraries, command names and paths below illustrate the boundaries, not a shipping API.

## One executable, distinct trust boundaries

```mermaid
flowchart TD
  B[Browser] --> W[Unprivileged web service]
  C[CLI or API client] --> W
  X[External service] --> W
  W --> P[Authentication and policy]
  P --> Q[Read models and change plans]
  Q --> R[Unprivileged host readers]
  Q --> H[Typed local helper socket]
  H --> Z[OpenZFS adapter]
  H --> S[Sharing adapter]
  H --> L[Platform adapter]
  R --> N[Native state]
  Z --> N
  S --> N
  L --> N
  A[SSH and configuration management] --> N
```

The [local monitoring commands](docs/decisions/0019-local-monitoring-cli.md) use the read models directly under the caller's identity. The diagram's client path applies to requests to a running service.

[Startup](crates/zino/src/main.rs) resolves the calling account and gives the [router](crates/web/src/web.rs) its host reader and PAM verifier. Tests replace both behind the same traits; the program has no switch for it.

## Technology choices

Use Rust and a small Cargo workspace. The following is the intended stack, not a list of installed dependencies. Start with the named choices rather than reopening the entire stack for each feature. Where alternatives remain, resolve them in the change that first needs them. No mandatory Node, Python, container, separate web server, cloud or storage database on the NAS.

| Area                      | Preferred approach                                                                                        | Boundary or remaining choice                                                                                                                                                                                                        |
| ------------------------- | --------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| HTTP and async            | Axum (`axum`) on Tokio (`tokio`), REST for requests and SSE for one-way updates                           | No per-browser polling loop. Browser and API share the same read models and plan service; HTML forms need no JSON round trip.                                                                                                       |
| Web UI                    | Askama (`askama`) for compile-time HTML templates, HTMX and small vanilla JS enhancements, custom CSS     | Embed HTML, icons, scripts and styles with `include_bytes!` or `rust-embed`. No CDN.                                                                                                                                                |
| Native queries            | `tokio::process::Command`, Serde (`serde`) and `serde_json`                                               | Fixed executable and argument vector, typed JSON fixtures, no shell and initially no `libzfs` bindings.                                                                                                                             |
| Application configuration | TOML and Rust types                                                                                       | Decide on a schema with the [configurator](docs/decisions/0059-setup-and-configurator.md). Keep native NAS state out of it.                                                                                                         |
| Sessions and local login  | `tower-sessions`, PAM via a [minimal in-tree binding](docs/decisions/0014-pam-binding.md)                 | [Foreground login](docs/decisions/0013-foreground-login.md) accepts only the invoking account, the [installed service](docs/decisions/0049-service-account-and-grants.md) asks the helper. Session state is not a storage database. |
| Single sign-on            | `openidconnect`, authorization code with PKCE                                                             | Map issuer and subject to identity, group claims to permissions. MFA belongs to the provider.                                                                                                                                       |
| Transport and secrets     | `rustls` for TLS, `secrecy` for sensitive values, systemd credentials                                     | These do not replace trusted proxy checks, explicit redaction or a separate key recovery plan.                                                                                                                                      |
| Linux services            | `systemctl` with fixed arguments, Rust `tracing` and journald for structured logs                         | Systemd supervises processes. ZED supplies event hints, not continuous metrics.                                                                                                                                                     |
| Notifications             | MiniJinja (`minijinja`) for operator-editable messages and Apprise via HTTP API or local CLI for delivery | Keep runtime message templates separate from Askama UI templates. Only expose approved fields to templates.                                                                                                                         |
| Configuration history     | Optional system Git CLI and existing SSH transport                                                        | `git2` (libgit2) and `gix` (Rust) are alternatives, not additional requirements. Consider `age` for separate encrypted recovery archives, never for putting credentials in history.                                                 |
| Deep diagnostics          | Optional `bpftrace` with reviewed profiles                                                                | Consider `libbpf-rs` later to embed selected eBPF programs. Neither is required for basic metrics.                                                                                                                                  |
| Public documentation      | GitHub Pages; Astro with Starlight is the suggested generator                                             | Build tooling belongs on the docs builder, not the NAS.                                                                                                                                                                             |

### Workspace and test layout

Keep policy and typed resources independent of rendering and OS calls. [ADR 0036](docs/decisions/0036-functional-core-and-crates.md) splits the code into internal crates that compile into one binary: rules in `core`, native commands in `system`, root checks in `helper`, the browser side in `web`.

Keep `cargo build --release` possible without Nix. The pinned development shell supplies Clippy, rustfmt, rust-analyzer, cargo-nextest, cargo-deny and cargo-llvm-cov. It uses the starter's Alejandra through treefmt for Nix, not a second Nix formatter. The lab pairs QEMU/KVM with Playwright. Follow the [operating modes](docs/CLI.md) and [planned integrations](docs/FEATURES.md#integrations) when planning client-facing code.

## Read path: what is true now?

1. Authenticate the requester and determine which resources and probes are in scope.
2. Run fixed queries with bounded duration, output and diagnostic detail. Keep the [discovery error](openspec/specs/zfs-inventory/spec.md#scenario-discovery-error) in the adapter result through serialization.
3. Normalize IDs, units, health and property sources once for the browser, CLI and API. Share short-lived, timestamped samples, but filter resources, events, errors and logs per caller.
4. Refresh on demand from the [native sources](docs/decisions/0002-system-as-source-of-truth.md). Keep property provenance separate from actor attribution.

[ADR 0003](docs/decisions/0003-zfs-cli-over-libzfs.md) covers the [verified Debian guest probes](tests/vm/README.md#inventory-queries). Test property sources, alternative units, missing fields, malformed output and unknown flags.

### ZFS capabilities: host support is not pool state

`SystemCapabilities` describes the observed host: ZFS, Samba, NFS, service manager, SELinux/AppArmor status, package manager and network backend. Keep the specific probes in the corresponding adapter. A single `Option` or boolean can lose the reason a probe failed. Distinguish absent, unsupported, denied and unknown from a positive result; retain observation time and diagnostic context.

| Scope                                  | Read-only evidence                                                                                                                                                                  | Interpretation                                                                                                                                                                                                                                                                                                            |
| -------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Host: `ZfsCapabilities`                | [`zfs version`](https://manpages.debian.org/trixie/zfsutils-linux/zfs.8.en.html), JSON 0.1                                                                                          | Keep userland and loaded kernel module versions separately, including distribution suffixes. Surface mismatches or missing evidence; do not infer every feature from a version threshold.                                                                                                                                 |
| Host: CLI support                      | Run the actual allowlisted read queries, check exit status and validate the shape of each response                                                                                  | Backports and partial JSON support are possible. Support for `zpool status -j` says nothing about `zfs get -j`. An access error is not proof of an unsupported flag.                                                                                                                                                      |
| Pool: `PoolCapabilities` keyed by GUID | Filter [`zpool get -j all`](https://manpages.debian.org/trixie/zfsutils-linux/zpool-get.8.en.html) for `compatibility`, `readonly`, `feature@…` and `unsupported@…` where available | Record [feature states](https://manpages.debian.org/trixie/zfsutils-linux/zpool-features.7.en.html) per pool. `disabled` means not enabled, `enabled` permits use, `active` means the feature affects the on-disk format. Preserve unfamiliar states and unsupported-feature reasons. Missing evidence is not `disabled`. |

Per-pool compatibility settings constrain feature enablement; they do not prove which flags are active. Refresh pool evidence with inventory and invalidate host observations after tool or module changes. Combine the [discovery results](openspec/specs/host-discovery/spec.md) with dataset prerequisites and caller policy only when evaluating a specific action.

## Who owns what?

| Resource                                    | Read or compare                                                   | Permitted ownership after write support                                                     |
| ------------------------------------------- | ----------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| Pools, VDEVs, filesystems, zvols, snapshots | OpenZFS CLI and native history                                    | Validated operations on explicit targets, no mirrored configuration tree                    |
| Samba                                       | Saved includes, `testparm -s`, active sessions and `sharesmb`     | A dedicated include such as `/etc/samba/zino.conf` after explicit bootstrap approval        |
| NFS                                         | Saved exports, `/var/lib/nfs/etab`, mount identity and `sharenfs` | `/etc/exports.d/zino.exports`, `/etc/nfs.conf.d/zino.conf`                                  |
| Services and schedules                      | Installed units, timers and D-Bus state                           | Dedicated `*.d/zino.conf` overrides or clearly named native units                           |
| Kernel and ZFS module settings              | Effective settings and ordered configuration                      | Only approved fragments such as `/etc/sysctl.d/90-zino.conf` or `/etc/modprobe.d/zino.conf` |
| Users, groups and permissions               | OS identities, ACLs and protocol status                           | Native tools with explicit policy; never rewrite account databases directly                 |
| Zino preferences                            | Own TOML and optional theme, rule and extension fragments         | Only Zino settings and credential references; no duplicate source of storage truth          |

`testparm` and `exportfs` report effective state, not file ownership. Combine their output with fragment provenance to apply [ADR 0005](docs/decisions/0005-native-configuration-dropins.md).

## Write path

The preview implements this path for [scrubs and TRIM](openspec/specs/maintenance-controls/spec.md) and, within an [explicit subtree](docs/decisions/0023-dataset-write-scope.md), for [snapshots and property changes](openspec/specs/dataset-changes/spec.md) and for [creation, cloning, recursive resets, destruction, rollback, single-file restore and encryption key changes](openspec/specs/dataset-lifecycle/spec.md), and for [work on existing files](docs/decisions/0043-work-on-existing-files.md), through the [foreground helper](openspec/specs/write-helper/spec.md). [Shares](openspec/specs/network-shares/spec.md) use it for Zino's own Samba and NFS files, [permissions and accounts](openspec/specs/file-access/spec.md) for the ACLs of a filesystem and the native account tools.

1. Authorize the exact actor, operation and resource. Reject writes in read-only mode at the service and helper boundaries, including requests from extensions or the CLI.
2. Build a plan from fresh state: stable IDs, expected values, affected dependents, actual changes, native operations, service reloads and irreversible steps. Treat missing dependency information as uncertainty. Never put secrets in previews.
3. Require explicit review and target confirmation for destructive steps. Bind approval to the plan, actor and observed state. Serialize conflicting work, re-read under the appropriate lock and refuse stale plans. A lock inside Zino cannot exclude SSH edits.
4. The helper validates the local peer, operation, target, arguments, allowed paths and preconditions independently. No arbitrary command, path, shell script or generic systemd method. Use fixed executables with argument vectors and reject option injection. The browser never supplies raw argv.
5. For owned files, stage on the same filesystem with restricted permissions, validate the resulting configuration, check for conflicts, replace atomically and reload only the affected service. Verify effective state and mount identity. On failure report what changed and whether safe restoration succeeded. Multi-command ZFS changes are not a transaction.
6. Re-read state and record sanitized results. A failed history push does not undo a successful storage change. Never blindly replay a destructive operation after a disconnect. Native writes run to completion and one at a time, also across a helper restart ([ADR 0030](docs/decisions/0030-native-writes-run-to-completion.md)); an answer that does not arrive in time is an unknown outcome.

## Identity, secrets and deployment

[ADR 0004](docs/decisions/0004-privilege-separation.md) defines the process boundary. The [CLI guide](docs/CLI.md) shows how the foreground deployment starts those processes, the [design of the installation](openspec/changes/install-zino/design.md) how the services do. `serve` maps authenticated callers to these roles; the helper enforces the maximum for the service ([ADR 0031](docs/decisions/0031-roles-in-serve.md)):

| Principal               | Proposed maximum access                                                                             |
| ----------------------- | --------------------------------------------------------------------------------------------------- |
| Viewer                  | Authorized inventory, dashboard and metrics                                                         |
| Operator                | Viewer plus explicitly granted logs, scrub controls and snapshots                                   |
| Administrator           | Explicitly enabled storage and service operations, still subject to read-only mode and confirmation |
| Automation or extension | Enumerated operations and resource subtrees only, e.g. `tank/proxmox` but not `tank/proxmox-old`    |

[ADR 0049](docs/decisions/0049-service-account-and-grants.md) gives Linux accounts the roles Viewer and Administrator. Apply [ADR 0009](docs/decisions/0009-oidc-authentication.md) before granting one to an OIDC identity. For OIDC use authorization code flow with PKCE and validate issuer, audience and callback flow. See the [provider configuration](docs/FEATURES.md#authentication-and-credentials) for group mapping.

Behind Caddy, Traefik or nginx, `--origin` names the external URL; the proxy ends TLS. Zino ignores all forwarded headers ([ADR 0050](docs/decisions/0050-loopback-listener.md)). Review session expiry, secure cookies, CSRF, origin checks, token revocation and log redaction before any write API. Leave certificate issuance to the operator.

Resolve [credential references](docs/FEATURES.md#authentication-and-credentials) only in the consuming service. Return **configured**, **missing** or **invalid**, never the value.

## Task and event flow

[ADR 0016](docs/decisions/0016-observe-native-work.md) defines the unprivileged sources and task identity. For the [native scheduling design](docs/decisions/0006-systemd-task-management.md), probe installed Debian templates such as `zfs-scrub-monthly@.timer` and `zfs-trim-weekly@.timer` and Debian's cron job. Check the effective calendar: reset inherited `OnCalendar=` entries before replacing them in an owned drop-in.

A task describes ID, kind, origin, actor if known, target, start/end, progress and sanitized message. Distinguish pending, running, paused, completed, failed, cancelled and unknown. Correlate observations by operation and stable target rather than creating one task per client. After a reconnect or restart re-read live state before emitting updates. An unknown terminal state is safer than fabricated success.

A central collector fans out authorized [server-sent events](openspec/specs/live-updates/spec.md). Bound the queue for each slow subscriber and provide resynchronization from a fresh observation.

## Interfaces and portability

Keep OS calls behind the adapters, not in the UI. Validate incoming event payloads and isolate integration failures at the [client and extension boundaries](docs/FEATURES.md#integrations).

Keep storage, sharing and OS-specific behavior separate. Introduce small Rust traits only at real seams: `ServiceManager`, `DiskProvider`, `MetricsProvider`, `EventProvider`, `Scheduler`, `ShareManager` and `CredentialProvider`. A `SystemdManager` can precede `FreeBsdRcManager` or `IllumosSmfManager` without implementing either port now. A Samba probe records service name (`smbd` or `smb`), config path, `testparm` path and version. Do not refuse an unknown distribution solely by name; disable writes whose prerequisites cannot be verified. Use Linux facilities fully. Support is based on tested capabilities, not a promise that every OS implements every feature. See the [platform strategy](ROADMAP.md#platform-strategy).

## Test and removal contract

Use sanitized fixtures for deterministic parser, policy and browser tests. For integration, pin a Debian guest image with matching OpenZFS module and userspace, then create fresh QCOW2 overlays and disposable sparse disks. Never attach host disks. The proposed full lab is a NAS with six test disks, a Linux SMB/NFS client, a replication peer with four disks and an optional isolated PVE node. Only the first guest is needed for 0.1.

Exercise concurrency, full filesystem, unavailable remote, missing mount, lost permissions, malformed output, service and host restart, partial writes and degraded disks. Verify both the UI and the native result. Use the second guest as an independent observer for the [release gates](ROADMAP.md#release-sequence), especially after uninstall and reboot.

## Decision index

A missing number was merged into another record: 0020 into 0037, 0027 into 0045, 0028 and 0029 into 0022, 0035 into 0030, 0038 and 0040 into 0023, "Restart the host through the helper" (0054 on its branch, a number that now belongs to the notifications) into 0056. 0044 was never used. Git holds the old text.

| ADR                                                            | Status   | Subject                                                 |
| -------------------------------------------------------------- | -------- | ------------------------------------------------------- |
| [0001](docs/decisions/0001-rust-single-binary.md)              | Accepted | Rust and embedded UI                                    |
| [0002](docs/decisions/0002-system-as-source-of-truth.md)       | Accepted | Native state is authoritative                           |
| [0003](docs/decisions/0003-zfs-cli-over-libzfs.md)             | Accepted | Structured CLI before library bindings                  |
| [0004](docs/decisions/0004-privilege-separation.md)            | Accepted | Separate HTTP and privileged operations                 |
| [0005](docs/decisions/0005-native-configuration-dropins.md)    | Accepted | Only own native fragments                               |
| [0006](docs/decisions/0006-systemd-task-management.md)         | Accepted | Native schedules through systemd                        |
| [0007](docs/decisions/0007-git-configuration-history.md)       | Proposed | Optional sanitized Git history                          |
| [0008](docs/decisions/0008-linux-first-portability.md)         | Accepted | Debian reference and capability-based ports             |
| [0009](docs/decisions/0009-oidc-authentication.md)             | Proposed | Delegated authentication; only OIDC still proposed      |
| [0010](docs/decisions/0010-nix-development-environment.md)     | Accepted | Nix for development, not deployment                     |
| [0011](docs/decisions/0011-standalone-over-cockpit.md)         | Accepted | Standalone application over a Cockpit module            |
| [0012](docs/decisions/0012-pool-summary-parser.md)             | Accepted | Pool summary JSON and empty listings                    |
| [0013](docs/decisions/0013-foreground-login.md)                | Accepted | Foreground login as the invoking account                |
| [0014](docs/decisions/0014-pam-binding.md)                     | Accepted | Minimal in-tree PAM binding                             |
| [0015](docs/decisions/0015-web-stack.md)                       | Accepted | Axum, Tokio and Askama; Debian build toolchain          |
| [0016](docs/decisions/0016-observe-native-work.md)             | Accepted | Unprivileged task observation                           |
| [0017](docs/decisions/0017-stream-dependency.md)               | Accepted | `futures-util` for server-sent events                   |
| [0018](docs/decisions/0018-visible-panel-activity.md)          | Accepted | Visible task panel counts as session activity           |
| [0019](docs/decisions/0019-local-monitoring-cli.md)            | Accepted | Local readers for monitoring commands                   |
| [0021](docs/decisions/0021-built-in-palettes.md)               | Accepted | Built-in palettes with original colors                  |
| [0022](docs/decisions/0022-foreground-helper.md)               | Accepted | Foreground write helper, its protocol and grants        |
| [0023](docs/decisions/0023-dataset-write-scope.md)             | Accepted | Explicit dataset subtree for writes                     |
| [0024](docs/decisions/0024-pool-and-disk-grants.md)            | Proposed | Pool and disk grants by explicit name                   |
| [0025](docs/decisions/0025-file-access-in-snapshots.md)        | Accepted | Snapshot comparison and file restore through the helper |
| [0026](docs/decisions/0026-encryption-key-input.md)            | Accepted | Encryption passphrases only at Apply                    |
| [0030](docs/decisions/0030-native-writes-run-to-completion.md) | Accepted | Native writes: complete, one at a time, across restarts |
| [0031](docs/decisions/0031-roles-in-serve.md)                  | Accepted | Roles in `serve`, maximum in the helper                 |
| [0032](docs/decisions/0032-snapshot-retention-with-sanoid.md)  | Accepted | Snapshot schedules and retention with sanoid            |
| [0033](docs/decisions/0033-share-grants-and-smb-passwords.md)  | Accepted | Share grants and SMB passwords                          |
| [0034](docs/decisions/0034-interface-foundation.md)            | Accepted | Server-rendered workspace with HTMX                     |
| [0036](docs/decisions/0036-functional-core-and-crates.md)      | Accepted | Functional core and internal crates                     |
| [0037](docs/decisions/0037-metric-history.md)                  | Accepted | Metrics stream and history in ring buffers              |
| [0039](docs/decisions/0039-error-scrub-in-the-helper.md)       | Accepted | Error scrub in the helper                               |
| [0041](docs/decisions/0041-smart-through-the-helper.md)        | Accepted | SMART data through the helper                           |
| [0042](docs/decisions/0042-connection-limits.md)               | Accepted | Connection limits with `hyper`                          |
| [0043](docs/decisions/0043-work-on-existing-files.md)          | Accepted | Long work on files in the helper                        |
| [0045](docs/decisions/0045-rustix-for-system-calls.md)         | Accepted | `rustix` for Linux system calls                         |
| [0046](docs/decisions/0046-release-process.md)                 | Accepted | Releases prepared by hand and built in CI               |
| [0047](docs/decisions/0047-accounts-and-acls.md)               | Accepted | Account grant and ACLs without extra tools              |
| [0048](docs/decisions/0048-debian-package.md)                  | Accepted | One Debian package with each release                    |
| [0049](docs/decisions/0049-service-account-and-grants.md)      | Accepted | Helper verifies Linux accounts, grants in one file      |
| [0050](docs/decisions/0050-loopback-listener.md)               | Accepted | Loopback port from systemd, HTTPS by a proxy            |
| [0051](docs/decisions/0051-module-parameters.md)               | Accepted | Module parameters and the boot image                    |
| [0052](docs/decisions/0052-configuration-files.md)             | Accepted | Settings of Zino in two TOML files                      |
| [0053](docs/decisions/0053-history-in-the-journal.md)          | Accepted | History in the system journal                           |
| [0054](docs/decisions/0054-notifications.md)                   | Accepted | Notifications through Apprise and webhooks              |
| [0055](docs/decisions/0055-pool-upgrade-grant.md)              | Accepted | Grant for upgrading a pool                              |
| [0056](docs/decisions/0056-host-control-grants.md)             | Accepted | Grants for services, power, clock and name              |
| [0057](docs/decisions/0057-foreground-socket.md)               | Accepted | Unix socket for a run by hand                           |
| [0058](docs/decisions/0058-native-error-text.md)               | Accepted | Error text of failed commands                           |
| [0059](docs/decisions/0059-setup-and-configurator.md)          | Accepted | Guide the setup with documentation and a list           |
| [0060](docs/decisions/0060-automation-tokens.md)               | Accepted | Tokens of limited scope and the write API               |
| [0061](docs/decisions/0061-remember-what-was-here.md)          | Accepted | Memory of pools and disks that were here                |
