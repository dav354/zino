# Roadmap

The unreleased [preview](README.md#try-the-preview) shows imported pools and native tasks after a PAM login with `serve`, or synthetic pools and tasks with `demo`. The [Debian test lab](tests/vm/README.md) supplies fixtures and end-to-end checks. The [baseline specs](openspec/specs/) cover the [0.1 explorer](openspec/changes/archive/2026-12-18-add-read-only-explorer/proposal.md) and the [first 0.2 change](openspec/changes/archive/2026-12-19-add-task-observation/proposal.md). No version has been released. Versions below order the work; they are not dates or promises of platform support. Keep the long tail here, not in hundreds of speculative issues.

## Release sequence

### 0.0.1 — prove the path through the system

An [internal checkpoint inside 0.1](openspec/changes/archive/2026-12-18-add-read-only-explorer/tasks.md#001-checkpoint-inside-01), not a required public tag. Prove one path from real OpenZFS on disposable Debian 13 virtual disks through a read-only Rust backend and authenticated API to a browser-rendered pool summary. Capture JSON fixtures and add GitHub Actions smoke checks.

### 0.1 — read-only ZFS explorer

- Deliver [host discovery](openspec/specs/host-discovery/spec.md) for OpenZFS versions, CLI support and per-pool flags, plus [pool and dataset inventory](openspec/specs/zfs-inventory/spec.md).
- Build the [dashboard, tree and read API](openspec/specs/explorer-ui/spec.md). Validate the startup mode and port as typed CLI options. Support [foreground PAM access and an isolated demo](openspec/specs/explorer-access/spec.md).
- **Exit:** fixture, API, Debian guest and Playwright scenarios pass. Changes made over SSH appear on refresh. Direct write attempts fail below the UI. The demo never touches the host. See the [task breakdown](openspec/changes/archive/2026-12-18-add-read-only-explorer/tasks.md).

### 0.2 — watch work happen

- Implemented: the [task panel](openspec/specs/explorer-ui/spec.md#requirement-task-panel) with [resizing](openspec/specs/explorer-ui/spec.md#requirement-adjustable-task-panel) and [inline history](openspec/specs/explorer-ui/spec.md#requirement-inline-maintenance-history), [shared sampling and reconnectable SSE](openspec/specs/live-updates/spec.md), [native tasks and journal history](openspec/specs/task-observation/spec.md) without root ([ADR 0016](docs/decisions/0016-observe-native-work.md)), [local `status` and `tasks` commands](openspec/specs/monitoring-cli/spec.md), [live host load on the dashboard](openspec/specs/live-metrics/spec.md) and [themes and density](openspec/specs/explorer-ui/spec.md#requirement-readable-appearance-and-density) with [built-in palettes](openspec/specs/explorer-ui/spec.md#requirement-built-in-palettes).
- Done: the [isolated OIDC trial](openspec/changes/archive/2026-12-20-explore-oidc-login/evidence.md) against Keycloak. It did not enable OIDC in `serve`; its open questions are recorded in [ADR 0009](docs/decisions/0009-oidc-authentication.md), which stays proposed until the managed service. The Homepage summary needs non-session credentials and stays with automation tokens in 0.5.
- Skipped in 0.2 and deferred until their prerequisites exist: running the existing smoke workflow on GitHub Actions and a trusted guest job (once a GitHub remote and an isolated KVM runner exist), and checking both Nix shells on native aarch64 Linux (once such hardware is available). The workflow stays in the repository unverified. Re-plan both as changes when they become possible.
- Keep the demo on the developer laptop or in a VM. No online demo: local runs exercise the actual binary without operating a public service or maintaining a second static replica.
- Dropped: a review of a Hardwareluxx monitoring alpha. The maintainer removed it from 0.2; no external feedback round is planned before a release decision.
- **Exit** ([passed in the Debian guest](openspec/changes/archive/2026-12-19-add-task-observation/evidence.md#live-updates)): start a scrub over SSH, close the browser, restart the service, reconnect two clients and recover one live task without interrupting or duplicating it.

### 0.3 — controlled ZFS writes

- Introduce the privileged write boundary, operator permissions, change plans, CLI previews and explicit destructive confirmation. Show known dependencies before operations.
- Implemented: [scrub and TRIM controls](openspec/specs/maintenance-controls/spec.md) through the [foreground helper](openspec/specs/write-helper/spec.md), started with `sudo` until the 0.5 installer provides a unit ([ADR 0022](docs/decisions/0022-foreground-helper.md)). See the [guest and fixture evidence](openspec/changes/archive/2026-12-20-add-maintenance-controls/evidence.md).
- Implemented: [snapshots and property changes](openspec/specs/dataset-changes/spec.md) within an [explicit dataset subtree](docs/decisions/0023-dataset-write-scope.md), so existing sudo grants do not expand on upgrade. See the [guest and fixture evidence](openspec/changes/archive/2026-12-20-add-dataset-changes/evidence.md).
- Implemented: [read-only CLI previews](openspec/specs/cli-previews/spec.md) with `zfsui plan`, sharing the browser's preview code. See the [guest and fixture evidence](openspec/changes/archive/2026-12-20-add-cli-previews/evidence.md). For SSH users they add little over native commands until destructive operations arrive.
- In progress after review and the [Debian probe](tests/vm/README.md#dataset-lifecycle-for-03): the [dataset lifecycle](openspec/changes/add-dataset-lifecycle/tasks.md) with creation, presets, recursive resets, destroy, clones, rollback, comparison, file restore and encryption ([ADR 0025](docs/decisions/0025-file-access-in-snapshots.md), [ADR 0026](docs/decisions/0026-encryption-key-input.md)).
- In progress before the lifecycle acceptance run: [rebuild the write path](openspec/changes/refactor-write-operations/proposal.md) after a whole-project review. One module per helper operation with uniform checks, typed helper responses, a grant set, native writes that run to completion one at a time, a plan service apart from HTML, and stronger tests ([ADRs 0027 to 0030](ARCHITECTURE.md#decision-index)). Writes must also survive a helper restart ([ADR 0035](docs/decisions/0035-writes-survive-helper-restart.md)). Shares, schedules and pool management build on it, so the plan service must not assume datasets.
- Moved to 0.6: [pool management](openspec/changes/add-pool-management/proposal.md) and the Ubuntu LTS trial. Operators with existing pools rarely need pool creation, it carries the highest risk, and the foreground grants would make replacing a disk slower than the native command. Sharing and installation show what is different about zfsui sooner.
- In 0.3 the helper's explicit grants are the operator permissions: a single signed-in account, scoped by `--datasets`. Viewer, Operator and Administrator roles need further identities and move to 0.5 with the managed service and login profiles.
- Scrub and TRIM controls, filesystems, zvols, recursive properties and inheritance, quotas, reservations, encryption and key handling, snapshots, comparisons, clones and rollback.
- Add versioned workload presets and advanced controls. CLI previews for the dataset lifecycle were dropped: the browser is the product, and `zfsui plan` keeps its existing forms.
- **Exit:** VM tests cover successful changes, stale plans, interruption, failure and refusal. Restore a test file and verify its contents. Do not ship untested destructive operations.

#### Dataset lifecycle work in 0.3

- Implemented: shared [grant checks](crates/zfsui/src/helper/datasets.rs), distinct dataset and snapshot names, typed property actions and [reply validation](crates/zfsui/src/helper/reply.rs). The browser and CLI share formatting and history reads. Dataset forms, reviews and tests now have separate modules.
- Destroy and rollback now [protect replication bookmarks](openspec/changes/add-dataset-lifecycle/specs/dataset-lifecycle/spec.md#scenario-bookmarks-at-risk). Deleting bookmarks is outside 0.3 because incremental replication may still need them.
- Use the [dataset lifecycle limits](openspec/changes/add-dataset-lifecycle/design.md#files-and-secrets) for larger comparison replies and a separate restore deadline. Keep other operations' limits unchanged.
- Keep file and key operations in separate modules of the existing helper. Extra processes would need their own grants and coordination. Keep Apply-only secrets out of clonable plans and debug output.

### 0.4 — interface and native file sharing

- First: [rebuild the interface](openspec/changes/rebuild-interface/proposal.md) as a dense workspace with tree, tabs, toolbar and dialogs ([ADR 0034](docs/decisions/0034-interface-foundation.md)). The [interaction design](docs/UX.md) had no milestone until now, and shares would otherwise be built twice.
- Share changes and SMB passwords need [their own grants](docs/decisions/0033-share-grants-and-smb-passwords.md). Decide in the share proposal how a dataset gets its mountpoint, because an unmounted dataset cannot be shared.
- Samba includes, NFS exports, effective versus saved configuration, external and conflicting shares, explicit adoption previews, `sharesmb` and `sharenfs` detection, mount guards and session visibility. Native users, groups, UID/GID, POSIX ACLs and a combined dataset and share wizard.
- Investigate Windows Previous Versions via `shadow_copy2` and snapshot schedules. Verify the native NFS `mountpoint` guard. Offer a browser-only GitHub Pages configurator that downloads a plan with packages, commands, TOML, systemd snippets, proxy examples and OIDC redirects. Never collect host credentials online.
- **Exit:** another VM mounts both protocols, tests allowed and denied access, reconnects after reboot and verifies that external configuration survives. An unmounted dataset never exposes the underlying directory.

### 0.5 — installation, maintenance and first external testers

- This is the first release for people outside the project. Order the work: installation and configuration, roles and login, schedules, then notifications.
- [Roles are enforced in `serve`](docs/decisions/0031-roles-in-serve.md); the helper enforces the maximum for the whole service. Snapshot schedules and retention use [sanoid](docs/decisions/0032-snapshot-retention-with-sanoid.md) so they survive uninstall.
- Add the dismissible [first visit and guided setup](docs/UX.md#first-visit), derived from actual state.
- Rewrite the README to show only what works, and merge or delete documents that repeat specs.
- Offer a JSON write API on the same plan service as the browser, once automation tokens exist.
- [Native scheduling](docs/decisions/0006-systemd-task-management.md) for scrub, TRIM, snapshot, retention and SMART jobs; long tests, disk temperatures and health. Reuse existing timers and detect duplicates, including Debian's `/etc/cron.d/zfsutils-linux`. Narrow host controls: relevant services, logs, hostname, clock, power actions and backend-aware network status. Keep DNS, firewall and kernel or package updates external.
- Moved to 0.9: static operator documentation, first planned for 0.2: the preview is small enough for the README, so a separate site was not worth building yet. Choose the build tool then; mdBook, Astro/Starlight and Zola were the candidates. Build it locally first and publish only after explicit approval.
- Require an independent rollback timer and reconnect confirmation before enabling any supported network edits. Otherwise keep network state read-only.
- Add notifications through Apprise and webhooks only, with routing, MiniJinja templates, retries, recovery messages, maintenance windows, history, tests and external heartbeat monitoring. Support protected files and systemd credentials. Extend login profiles with audited local recovery, trusted reverse proxy settings and automation tokens. Map signed-in identities to the [Viewer, Operator and Administrator](ARCHITECTURE.md#identity-secrets-and-deployment) grants, moved from 0.3 where the helper's flags are the only permissions.
- Introduce TOML configuration and an exportable JSON Schema shared by the server, setup and configurator. The port is the only setting in 0.1, so a file parser and schema generator would add dependencies without a second consumer.
- Add the [CLI setup and install flow](docs/CLI.md): keep manual foreground use, offer optional configuration, and provision a non-login service account, systemd units, restricted helper socket and scoped credentials only when requested. Test idempotent install, manual configuration and safe uninstall. Explore a generic Linux binary. Add per-user layout settings. Moved to 0.7: operator-defined themes, Base16/Base24 palette import, a high-contrast theme and live preview. High contrast was planned for 0.2 but left out of the built-in palettes in favor of the palettes operators asked for. Ship the [built-in palettes](docs/decisions/0021-built-in-palettes.md) as theme files in the same format, so there is one theme path.
- **Exit:** a tester outside the project installs zfsui on an existing Debian server, uses it and removes it with the published instructions. Maintenance runs with the UI stopped. Test failed delivery and recovery, lost identity provider, missing secrets and removal of the UI. Check native jobs after reboot.

### 0.6 — pools, change history and recovery

- [Pool management](openspec/changes/add-pool-management/proposal.md) with disk protection and [explicit grants](docs/decisions/0024-pool-and-disk-grants.md), device replacement first. Then import and export, creation with deterministic layout comparisons, optional hardware checks, expansion and an Ubuntu LTS trial in the VM matrix. Refuse attempts against system disks in VM tests.
- [Optional local Git history](docs/decisions/0007-git-configuration-history.md), redacted external change detection, diffs, tags, remote backup and selective restore. Add NAS Doctor, space breakdown, growth projections, restore verification, a standalone rebuild guide, encrypted recovery export and a reviewable redacted support bundle with Markdown or BBCode excerpts.
- Correlate latency regressions with Git changes, journal events and tasks. Compare, investigate or propose a selective revert, then monitor the result. Explore snapshot browsing, individual file and directory restore, temporary clones and read-only recovery shares. Demonstrate mixed SSH and UI changes followed by uninstall.
- **Exit:** survive an offline Git remote, full system partition and missed events. Restore selected configuration on a fresh VM without copying secrets or pretending to restore data. Verify the separate key recovery procedure.

### 0.7 — stable API for other tools

- Stabilize REST v1, generated OpenAPI, event and task schemas, CLI, webhooks, scoped tokens and local sockets. The extension system and SDK moved to [later candidates](#later-candidates--retain-do-not-schedule-yet): the API, events and tokens serve external tools first. Share secret-free community presets via URL fragments and review declarative themes, presets and notification rules through GitHub pull requests.
- Serve the scoped Homepage summary (`GET /api/v1/summary`) with automation tokens. Add the theme files, palette imports and high-contrast theme moved from 0.5.
- Trial Rocky Linux and AlmaLinux. Document service names, security policy differences and capability failures.
- **Exit:** an external script reads state, follows events and starts one granted operation with a scoped token. It cannot act outside its grant, a revoked token stops working at once, and the client still works after an upgrade within v1.

### 0.8 — replication and verification

- ZFS send/receive over SSH, source and destination selection, initial and incremental transfers, progress, interruption and resumption where supported, retention, scheduling and remote status. Separate replication success from verified restore. Compare syncoid, which comes with [sanoid](docs/decisions/0032-snapshot-retention-with-sanoid.md), with zrepl and built-in transfers.
- **Exit:** interrupt a two-guest transfer, recover without destroying an unrelated destination, verify restored data, and demonstrate bounded access and safe retention when snapshots are shared.

### 0.9 — hardening and beta

- Measure release binary size and idle memory against the [footprint targets](VISION.md#measure-the-footprint). Review privilege separation, authorization, proxy trust, API input, secret handling, concurrent operations and upgrade paths. Run failure injection, longer hardware trials, accessibility and density reviews. Trial Fedora and openSUSE Leap. Document unsupported combinations rather than weakening checks.
- **Exit:** reproduce degraded pool, bad drive, missing mount, lost connectivity, exhausted disk space and host restart scenarios. Resolve release-blocking data loss and access-control risks before a release candidate.

### 1.0 — stable Debian storage management

- Publish the tested support matrix, binary and Debian packaging, install/uninstall and upgrade paths, admin guide, API reference, recovery instructions, troubleshooting and changelog. Evaluate a Nix package separately from runtime support.
- **Exit:** install without Nix on clean Debian, check for `/nix/store` references, upgrade an existing installation, run a long soak, then remove zfsui and reboot. Verify pools, SMB/NFS access and native timers from a second machine. Repeat for every officially supported target. No BSD or optional integration blocks 1.0.

## Later candidates — retain, do not schedule yet

| Area                             | Work to evaluate                                                                                                                                                                                             | Evidence needed before promotion                                                                                                                                                            |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Block storage and Proxmox VE     | iSCSI via Linux LIO first, PVE storage plugin with dataset-scoped credentials, then NVMe/TCP via `nvmet`. Map VM disk create, grow, snapshot, clone, rollback, detach, delete and status to zvol operations. | Verify the current PVE plugin contract, node access and fencing. Test mapping cleanup, retries and denial outside the delegated subtree on a disposable PVE node.                           |
| Dependency map                   | Disks → VDEVs → pools → datasets → shares, VM disks, replication and snapshot policies. Extend the early impact list to an interactive graph.                                                                | Show unknown consumers explicitly and test stale external data.                                                                                                                             |
| Physical layout                  | Enclosure and bay maps, stable device IDs, temperatures, manual slot overrides, SES and locate LEDs.                                                                                                         | Match serial, WWN, by-id path and VDEV GUID after reboot and hot swap on real hardware.                                                                                                     |
| Observability                    | Bounded local history, downsampling, latency histograms, Prometheus/VictoriaMetrics, OTLP metrics/logs/traces, Grafana/Tempo, journald to Vector/Loki and optional SNMP.                                     | Publish idle cost, retention and export privacy. No mandatory monitoring stack.                                                                                                             |
| Advanced diagnostics             | Performance analyzer, opt-in eBPF/bpftrace profiles and a flight recorder around latency, checksum, OOM, network, SMART, degraded pool and replication events.                                               | Bound duration, privileges and output. Correlate pre/post metrics with logs, tasks and ZFS events.                                                                                          |
| MCP and assisted administration  | Disabled, read-only, bounded diagnostics, then suggested change plans. Explore local AI clients for tuning and debugging.                                                                                    | No autonomous writes, arbitrary commands or unreviewed traces. Show evidence, risk and approval in the normal UI.                                                                           |
| Automation and dashboard clients | Homepage widget API, MQTT discovery for Home Assistant, n8n, Ansible collection, Terraform provider and Stylix palette import.                                                                               | Use the same scoped API and events as other clients.                                                                                                                                        |
| Community services               | Restic, Borg, rclone, sanoid, zrepl, Proxmox Backup Server, NUT/UPS, fan control, IPMI, Tailscale, Grafana panels and external container dashboards.                                                         | Separate service lifecycle and permissions. Never absorb app, container or VPN management into core.                                                                                        |
| Extension system and SDK         | [Manifest, separate service](docs/INTEGRATIONS.md#external-service-example-ups-monitoring), reviewable permissions, declarative widgets and an SDK. Postponed from 0.7 because nobody has asked for one yet. | A concrete third-party integration that the API, events and tokens cannot serve. A separately upgraded reference extension cannot escape its grants and can crash without breaking storage. |
| More notification channels       | Direct SMTP, sendmail, ntfy and MQTT. Postponed from 0.5 because Apprise and webhooks already reach them.                                                                                                    | An operator who cannot run Apprise or receive a webhook.                                                                                                                                    |
| CLI apply                        | Apply reviewed plans from the terminal through the helper. 0.3 previews only, because a second confirmation path would duplicate the browser's typed confirmation and session binding.                       | A terminal confirmation that binds to the reviewed plan and state as strictly as the browser, tested against stale plans and replays.                                                       |
| Internationalization             | Move user-facing strings into one JSON translation file per language.                                                                                                                                        | Render the same workflow in two languages and verify that missing translations fall back to English.                                                                                        |
| Nix and developer experience     | Package, optional NixOS service module, declarative mode exporting Nix rather than editing generated files. Consider one-command demo and VM lab entry points.                                               | Prove generated configuration remains untouched, and Debian remains independent of Nix.                                                                                                     |

### Engineering baseline by milestone

- **0.3:** choose a license before publishing the repository. Add a `deny.toml` for licenses, sources and advisories, and workspace lints that require a safety comment on every `unsafe` block.
- **0.3:** [rebuild the guest lab in Python](openspec/changes/rebuild-test-lab/proposal.md) with a prepared image and independent scenarios, before the interface changes the browser tests.
- **0.4:** automated accessibility checks and screenshot comparisons in Playwright. Fuzz the helper protocol and the native output parsers with `cargo-fuzz`; property tests cover known shapes, not arbitrary bytes from a peer.
- **0.5:** a written threat model and `SECURITY.md` before external testers. Harden both systemd units and check them with `systemd-analyze security`. Run CI once a remote exists, with automated dependency updates.
- **0.9:** signed releases with checksums, an SBOM and dependency data embedded by `cargo-auditable`.
- **Crates:** keep one published binary. Split internal crates after the lifecycle acceptance and before the 0.4 interface, so that the privileged helper cannot depend on HTTP or HTML code ([ADR 0036](docs/decisions/0036-functional-core-and-crates.md)). Do not publish a general ZFS crate: [zfskit](https://crates.io/crates/zfskit) already wraps the JSON commands, and a public API would add a second product to maintain. Publish a small client crate for zfsui's own API after 0.7 if someone needs it.
- **Minimum OpenZFS version:** 2.3, the first release with the JSON output from [ADR 0003](docs/decisions/0003-zfs-cli-over-libzfs.md). Verify and state it in the support matrix; older hosts get an explanation instead of an empty inventory.

### Planned libraries by milestone

The [technology choices](ARCHITECTURE.md#technology-choices) name libraries the preview does not use yet. The preview has in-tree sessions, PAM, logging to standard error and embedded assets instead. Revisit each one when its milestone needs it, not earlier:

- `tower-sessions`: 0.5, when the managed service serves several identities and sessions may need to survive restarts. Keep the in-memory store while one foreground account signs in.
- `secrecy`: 0.5, with systemd credentials and stored automation tokens. Until then `Passphrase` and the PAM binding overwrite their own buffers.
- `tracing`: 0.5, when systemd units need structured journald fields. Until then the foreground processes write plain lines to standard error.
- `zbus`: 0.5, for native scheduling and service state over D-Bus ([ADR 0006](docs/decisions/0006-systemd-task-management.md)).
- `rust-embed`: only if embedded assets outgrow `include_str!`, for example icons in 0.4 or operator themes in 0.7.

## Platform strategy

Debian 13 with administrator-installed OpenZFS is the reference ([ADR 0008](docs/decisions/0008-linux-first-portability.md)). Ubuntu LTS is the next primary candidate. Rocky, AlmaLinux, RHEL, Fedora and openSUSE Leap need their own tests before any secondary support claim. Arch, Tumbleweed and other systemd distributions are community candidates. Track kernel/module compatibility, service names, SELinux/AppArmor, packaging and networking independently of the distro label. Run a shared VM suite across OS images and compare native configuration before install and after uninstall. Primary support needs packages and upgrade tests; secondary targets need VM coverage and documented limits, with RPMs where justified. Community ports use a generic binary or community packaging.

Keep FreeBSD open as a future native backend: try ZFS-only first, then evaluate rc.d, syslog, periodic, GEOM, CTL, BSD NFS and Samba. Revisit priority if a maintainer appears. OmniOS and OpenIndiana are experimental community possibilities, with SMF, illumos ZFS output, native SMB, COMSTAR and DTrace to investigate. No parity promise. Windows, macOS and Oracle Solaris are outside the server plan.

## Delivery on GitHub

Use GitHub milestones for the active release, issues linked to reviewed scenarios and optionally a project board. Future Actions: fast formatting, Clippy, unit and fixture checks on changes; isolated Debian smoke and browser tests on pull requests; multi-VM and fault tests nightly; upgrade, recovery and uninstall checks for releases. Do not run untrusted contributions on a privileged persistent KVM host. Evaluate Astro/Starlight on GitHub Pages for static documentation, demo guidance, integration recipes, configuration and API references, and the secret-free configurator. The [smoke workflow](.github/workflows/check.yml) covers Rust formatting, Clippy, Cargo tests and fixture consistency. Guest checks and release automation are not wired up yet. When a remote exists, also run `nix flake check` and `openspec validate` there or pin the runner's Rust toolchain to the shell's, since the workflow currently uses the runner's default Rust, and configure `cargo-deny` for licenses, sources and advisories.

## Open decisions

- What is the public name? `zfsui` is internal: it is generic and leaves out SMB and NFS. The name should not suggest an operating system, since zfsui runs on the one already installed. Decide with the license, and rename paths, units and commands before 0.5 installs them.
- Which license? AGPL-3.0 keeps modified versions open even when they are only offered as a service; MIT or Apache-2.0 allows the widest reuse. Decide before publishing the repository.
- Which Debian/OpenZFS combinations and output variants beyond the [OpenZFS 2.3.9 guest](tests/vm/README.md#inventory-probes-for-01) can we support? Verify unprivileged access and each command's output contract per [ADR 0003](docs/decisions/0003-zfs-cli-over-libzfs.md).
- How should zfsui handle the pool states below? A trial of the preview on Ubuntu 26.04 (OpenZFS 2.4.1) and Proxmox VE 9.3 (2.4.4) needed no code change, but found these gaps. They likely affect 2.3.9 too, which was not tested for them.
  - One unusual pool hides data of all pools: a sequential rebuild without an earlier scan breaks tasks and maintenance, a suspended pool breaks the topology, and a device named like its pool breaks both. Fix this first and limit such an error to its pool.
  - Scrub plans ignore a read-only pool and a running error scrub, although native ZFS then refuses the command. They also give no warning for a suspended pool.
  - The topology omits special, log, cache and spare devices, so a pool can be degraded with every shown device online. Error scrubs, raidz expansion and device removal are not shown either.
  - A helper with a dataset grant may still scrub and trim every pool ([ADR 0023](docs/decisions/0023-dataset-write-scope.md)), on Proxmox VE also the system pool. Decide between a pool scope and a clear start message.
- Decide how a managed service verifies additional identities without giving HTTP access to password hashes.
- How large can a host get? Every dataset write reads all datasets with a 4 MiB output limit per native reading, so a host with thousands of datasets may refuse every write as unreadable. Measure in the lab before 0.9 and decide between scoped readings and a larger limit.
- Running `serve` as root through `sudo` was considered for 0.2 and rejected: it breaks [ADR 0004](docs/decisions/0004-privilege-separation.md) and [ADR 0013](docs/decisions/0013-foreground-login.md), and group membership suffices. Revisit a typed helper for `zpool events` and `zpool history -il` only if actor attribution becomes a requirement.
- Which operations can safely support adoption, selective rollback or network changes? Leave the rest view-only. Agree on notification and backup behavior during outages.
- Which targets have maintainers, test hardware and a sustainable CI cost? Revisit optional components only when a specific workflow needs them.

See the [catalogue](docs/FEATURES.md) for behavior, [architecture](ARCHITECTURE.md) for boundaries and [AGENTS.md](AGENTS.md) for versioning and changelog rules.
