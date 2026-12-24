# Planned behavior

Details of planned features that go beyond their entry in the [roadmap](../ROADMAP.md), which decides scope and time. Nothing here works yet. What works is in the [command line guide](CLI.md), the [API](API.md) and the [baseline specs](../openspec/specs/). Names, paths and formats are sketches, not a promise.

## Storage

- **Space analyzer:** separate live data, descendants, snapshots and refreservations with the `usedby*` properties. Explain why deleting a file may free nothing, which snapshots still hold its blocks and which clones block deletion. Estimate a selection as a whole, not as the sum of overlapping estimates. Show growth and projected exhaustion only with enough history.
- **Dependency map:** mark each relation as observed, inferred or missing. A disconnected PVE client is no proof that no VM uses a disk.
- **External jobs** such as a backup or a UPS test may appear in the task panel without any storage rights.

## Sharing

- A share from Zino's own fragment is **Managed**, any other **External** and view-only, an ambiguous one a **Conflict** that needs review. Show invalid or shadowed definitions instead of flattening them. Adoption is a separate proposal that says what the administrator must move or remove.
- Never duplicate a share that ZFS already provides. Check the identity of the dataset at the mountpoint before activating an export.
- Show filesystem permissions, POSIX ACLs, numeric IDs, protocol limits and SMB sessions together. For Previous Versions reuse an existing snapshot schedule or propose a dedicated one.

## Host and NAS Doctor

- Show upcoming, last and missed runs of timers and conflicting jobs. Hostname, service reload, shutdown and reboot each need their own permission. Detect the network backend, resolver and time service in use; never require a migration.
- **NAS Doctor** explains findings with evidence and next steps and applies nothing. It checks redundancy and capacity, the age of scrubs and replication, `sync=disabled` on VM storage, duplicate timers, SMART coverage, snapshot retention, unprotected export paths, unverified backups and untested key recovery. A missing optional tool is a gap in capability, not a failed pool.

## Notifications

- Targets, rules and message templates are separate. A rule selects events by severity, category and resource, names its targets and sets a cooldown and a repeat interval. Example: a degraded pool goes to Apprise at once, a finished scrub into a webhook digest, and the recovery to whoever saw the failure. Another webhook can reach n8n or Home Assistant.
- Log every notification to journald. Besides retries, history and maintenance windows, support deduplication, quiet hours and summaries. Show a failed delivery apart from the incident. Report missing fields and invalid templates before activation, preview with invented data and show an event-by-target matrix.
- `zino notify` takes structured input from ZED, systemd and scripts, also while `serve` is stopped.

## Change history and recovery

Extends [ADR 0007](decisions/0007-git-configuration-history.md).

- Keep a private repository in `/var/lib/zino/history/` with a manifest and deterministic exports for system, ZFS, Samba, NFS, schedules and Zino. Store the origin of each property, so that a restore does not turn inherited values into local ones. Leave out values that always move, such as temperatures, free space, ARC and IOPS.
- Commit only real differences, with task, actor and an optional comment. Collect `inotify` events and compare them with `zpool history -il` and fresh readings; consider APT hooks as in etckeeper. A selective restore makes a new commit and never rewrites history. A timer retries pushes, and **Push now** and **Test connection** are offered. Show the last successful push, its remote and branch, the queue and the last error.
- Never commit raw `/etc`, password hashes, Samba account databases, tokens, private keys or ZFS keys, not even to a private remote.
- A recovery export covers pools, properties, users with numeric IDs, shares, network settings, timers, module parameters, replication, disk mappings and Zino's settings. It comes encrypted and with a rebuild guide that works without Zino. Restore secrets separately, account for credentials bound to hardware, and keep the recovery key off the NAS. It never brings back an erased pool or a destroyed snapshot.
- For replication, tell apart the last snapshot sent, the last completed transfer, the last successful restore test and the last scrub. A restore test makes a temporary clone, reads and compares known data, cleans up and reports exactly what it checked. Neither a finished transfer nor a healthy source proves recovery.

## Diagnostics

- Show latency, queue depth, wait and request-size histograms before offering a trace. Trace profiles cover block and filesystem latency, slow disks, process I/O, TCP retransmits, NFS, scheduler delay and sync writes, limited in devices, duration and output.
- A flight recorder keeps ten minutes before and five after an incident in a buffer of limited size. A trace can start only after its trigger unless it already runs. Show journal, tasks and configuration changes on the same zoomable timeline. A correlation is not proof of a cause.
- A support bundle lists topology, properties, SMART, versions, logs, metrics, hardware and failed tasks. Redact secrets, names, paths, addresses and device IDs before the preview, allow removing parts, and never upload it.

## Commands and installation

| Command     | Purpose                                                                                                           |
| ----------- | ----------------------------------------------------------------------------------------------------------------- |
| `setup`     | Choose deployment, login, allowed users, service account and secrets; preview, then save                          |
| `install`   | Show and apply the systemd service and the Samba include; an unchanged installation gives an empty diff           |
| `uninstall` | Remove units and sockets; review private files; keep pools, shares, the Samba include, native drop-ins and timers |
| `doctor`    | Explain [capabilities](../ARCHITECTURE.md#zfs-capabilities-host-support-is-not-pool-state)                        |
| `auth`      | Show the status, test OIDC, or `recovery --ttl 15m`                                                               |
| `notify`    | Send a notification from a script                                                                                 |
| `recovery`  | Review an exported configuration for selective restoration                                                        |
| `mcp`       | Start the optional MCP adapter on stdio                                                                           |

- `setup` is optional and may become a step of `install`. Saving a configuration enables nothing. Creating a human Linux account is a separate action, never a side effect of choosing a login.
- systemd runs the same `serve` process. The service user is not the person who signs in ([ADR 0009](decisions/0009-oidc-authentication.md)). An existing account or unit does not become the installer's own. Add `zino-helper.service` only if needed.
- `uninstall` separates stopping the service from deleting private state, and keeps accounts, secrets and files that others provided.
- `auth recovery` needs an authorized local administrator, expires and leaves an audit entry. It is no automatic fallback to PAM.
- Presets: Minimal, Home NAS, Proxmox Storage, SOHO, Observability, Existing Server and Air-gapped.

Configuration under consideration: `/etc/zino/config.toml`, ordered overrides in `config.d/`, then `themes/`, `notifications.d/`, `templates/` and `secrets/`, which is never exported. Define precedence, schema validation and what can reload before relying on overrides.

### Configurator

The configurator on GitHub Pages and the local wizard share one generated schema and versioned presets. A link such as `/configurator/#preset=proxmox&theme=gruvbox` holds only public preset names. The page sends none of the visitor's settings and prints placeholders for secrets. Its output is never piped into an installer. The wizard adds detection, conflict reports, tests of login and notifications and a reviewed apply.

## Authentication and credentials

- The configuration can enable PAM, OIDC or both, with a default provider and allowed groups for PAM. For OIDC it names issuer, client, scopes and the groups claim, and maps groups to Administrator, Operator and Viewer. A redirect to the provider can be automatic. Authelia, Authentik, Keycloak and Entra ID are candidates.
- If the provider runs on this storage and is down, recovery goes through a trusted local administrator.
- `credential:NAME` refers to a secret, also for Apprise and webhooks. The service reads it from `$CREDENTIALS_DIRECTORY` (`LoadCredential=`), only where it is used. The source can be a root-owned `0600` file below a `0700` directory; that is no encryption. Evaluate `LoadCredentialEncrypted=` together with recovery of machine-bound material. Secrets never appear on a command line. Any tool can provide the source file, for example SOPS, agenix, Vault Agent or Ansible Vault.

## Integrations

All clients use the same permission checks: protected Unix sockets locally, HTTPS remotely, with OpenAPI published from the versioned API.

- `GET /api/v1/summary` for Homepage gives hostname, health, pool counts, used and total bytes, alerts and running tasks, limited to visible resources. Later scoped routes start a scrub or create volumes and snapshots.
- **Events** for automation have a version and a name such as `pool.scrub.completed`, `pool.health.changed`, `dataset.property.changed`, `snapshot.created`, `disk.smart.warning`, `share.created` or `task.failed`, plus typed fields. Define identity, replay and deduplication first: a replayed event must not start a second destructive operation.
- **Proxmox VE:** a small storage plugin on the PVE nodes, nothing on the NAS. Its definition holds the endpoint, a token limited to `tank/proxmox`, nodes, transport, block size, compression and thin provisioning. Guest traffic goes directly to Linux LIO or `nvmet`, never through the API. Deleting checks that the disk is detached and removes the right mapping before the volume. Prefer NFS where it suffices and compare with the existing ZFS over iSCSI first. Warn that uninstalling Zino ends management through the API even if an export keeps working.
- **MCP** is off by default and needs no AI service. Read-only tools return health, properties, ARC, latency, disks, events, tasks, metrics and configuration findings. `run_trace` takes only reviewed profiles. `propose_change` prepares a normal plan, never destructive steps, `sync=disabled`, arbitrary commands or generated BPF. Only the human gets **Reject**, **Apply** and **Apply and monitor**. Everything must also be possible without MCP.

### External service example: UPS monitoring

A package `zino-nut` ships its own systemd unit, a private socket and a TOML manifest, in any language. The host installs, logs and upgrades it; nothing loads into Zino's process.

The manifest names an ID, version and API version, the unit and socket, a page with section, title and icon, and the requested scopes, for example `system.read`, `events.subscribe` and `tasks.create`. Only an administrator grants them. Authenticate the service independently of its claimed name and limit its tasks to its own origin. It returns declarative widgets such as a gauge with title, value, unit and status, which the core renders with the same theme; third-party JavaScript never runs. An unavailable extension must not block pool discovery.
