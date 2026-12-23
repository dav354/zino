# Integration examples

Only interfaces marked as part of the preview are available today. The remaining examples describe plans, not valid installation files. The [roadmap](../ROADMAP.md) defines when to review them. The [technology choices](../ARCHITECTURE.md#technology-choices) explain which dependencies belong on the host.

## Shared API and events

The web UI, CLI, Proxmox adapter, external services and optional MCP client should use the same permission checks. Publish OpenAPI from the versioned API. Use protected Unix sockets locally and HTTPS remotely. Never expose the privileged helper as an extension API.

| Example interface                                | Consumer and intent                                                                                                                                                        |
| ------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /api/v1/pools`, `GET /api/v1/inventory`     | Read authorized inventory without importing it. Both exist in the preview; see the [inventory contract](../openspec/specs/explorer-ui/spec.md#scenario-partial-inventory). |
| `GET /api/v1/summary`                            | Homepage widget: hostname, health, pool counts, used and total bytes, alerts and running tasks, limited to visible resources.                                              |
| `GET /api/v1/tasks`, `GET /api/v1/events`        | [Preview task stream](#preview-task-stream): load current work and follow authorized changes over SSE.                                                                     |
| `GET /api/v1/metrics`                            | [Preview metrics stream](#preview-metrics-stream): current ARC, CPU, pressure, network and disk rates over SSE.                                                            |
| `POST /api/v1/pools/tank/scrub`                  | Future explicit maintenance action. Not part of the read-only explorer.                                                                                                    |
| `POST /api/v1/volumes`, `POST /api/v1/snapshots` | Future scoped operations for clients such as PVE, still subject to validation and policy.                                                                                  |

### Preview task stream

In `serve`, use the same session as the inventory. `GET /api/v1/tasks` returns `tasks`, `operations`, `observed_at`, `epoch`, `error` and `pool_errors`. `operations` holds the last 100 changes applied through Zino with account, target, times, a `note` and the `outcome` `running`, `completed`, `failed`, `cancelled` or `unknown`; a restart clears them. `pool_errors` maps each pool whose status alone was unreadable to its error; its last known tasks stay marked `stale`. `GET /api/v1/history` returns `history.data` or a sanitized `history.error` such as `denied`. History reads up to 200 recent journal records per source and returns recognized events in time order.

Open `GET /api/v1/events` for server-sent events. Replace the entire list on `snapshot`, upsert by `id` on `task` and `operation`, delete by `id` on `removed` and update `error` and `pool_errors` on `status`. A task ID identifies native work, not an SSE message. TRIM has one row per pool; separate runs during downtime cannot be distinguished.

Send the last SSE ID as `Last-Event-ID` when reconnecting. The server retains 64 changes in memory. An invalid or expired position, a different process epoch or subscriber lag triggers a snapshot. These updates are for display, not a durable automation queue. A stream does not extend the session. The visible browser panel sends `POST /api/v1/keepalive` in `serve` only. Sign in again after logout, expiry or restart.

### Preview metrics stream

`GET /api/v1/metrics` uses the same session and sends an SSE event `metrics` on connect and every 2 seconds. Each event is a complete sample with no ID; missed samples are not replayed. The sample has `observed_at` and the sections `arc`, `cpu`, `pressure.cpu`, `pressure.memory`, `pressure.io`, `network` and `disks`. Each section holds `data` or a sanitized `error`, such as `denied`. Byte rates per second and `busy_percent` are `null` until two comparable readings exist, for example after a counter reset or a replaced device. `network` omits `lo`. `disks` lists whole, non-removable devices with I/O since boot and marks zvols with `zvol: true`. Pressure values are the kernel's 10-second averages in percent. All streams share one collector. A stream does not extend the session.

Sampling runs for as long as `serve` does ([ADR 0037](decisions/0037-metric-history.md)). `now` holds one number per charted series: `cpu` in percent, `arc` and `other` in bytes of memory, `disk_read`, `disk_write`, `net_receive` and `net_send` in bytes per second, and `busy:<disk>` in percent. The four rates also exist per device, such as `disk_read:sda`. A series without a reading is missing. `GET /api/v1/metrics/history/{range}` with `hour`, `six_hours`, `day`, `week` or `month` returns 120 averages and peaks per series; add `?devices` for those of single disks and interfaces. They end at `end`, in seconds since the epoch, and are `step_seconds` apart; `null` marks a gap. Each series also reports `mean` across all samples in the range, or `null` if there were none. `since` is the time of the first reading.

### Future automation events

A successful scrub could notify a backup service without coupling the two services. Example event payload:

```json
{
  "version": 1,
  "event": "pool.scrub.completed",
  "pool": "tank",
  "duration_seconds": 8421,
  "errors": 0,
  "repaired_bytes": 0
}
```

Other event families include `pool.health.changed`, `pool.scrub.started`, `pool.trim.completed`, `dataset.created`, `dataset.property.changed`, `snapshot.created`, `disk.smart.warning`, `share.created` and `task.started`, `task.completed`, `task.failed`. Define identity, replay and deduplication semantics before relying on delivery for automation. A replayed event must not start a second destructive operation.

## External service example: UPS monitoring

The extension system is a [later candidate](../ROADMAP.md#later-candidates--retain-do-not-schedule-yet), not part of 0.7. This sketch keeps the idea.

A Debian package could ship `zino-nut`, its own systemd unit, a private socket and a TOML manifest. The service can be written in any language. It is installed, logged and upgraded by the host, not by an in-process plugin loader.

```toml
[extension]
id = "nut"
name = "UPS Management"
version = "1.2.0"
api_version = 1

[service]
unit = "zino-nut.service"
socket = "/run/zino-nut/api.sock"

[ui]
section = "system"
page = "ups"
title = "UPS"
icon = "battery"

[permissions]
scopes = ["system.read", "events.subscribe", "tasks.create"]
```

The manifest requests permissions. Only an administrator grants them. Authenticate the service independently of its claimed name. Restrict its tasks to its own origin. A UPS self-test appears next to native tasks and uses the same theme. A declarative widget might return `{"type":"gauge","title":"UPS Battery","value":93,"unit":"%","status":"healthy"}`. Render known components in the core; never evaluate third-party JavaScript. An unavailable extension must not block pool discovery. Start with a reference service and events; richer pages can follow later.

## Authentication and credentials

Use existing PAM accounts for manual access. A managed deployment can select PAM, OIDC or explicitly enable both. This example opts into both; it does not prescribe a mandatory group or create any of these identities.

```toml
[auth]
default_provider = "oidc"

[auth.pam]
enabled = true
allowed_groups = ["nas-admins"]

[auth.oidc]
enabled = true
issuer = "https://auth.home.arpa/application/o/zino/"
client_id = "zino"
client_secret = "credential:oidc-secret"
scopes = ["openid", "profile", "email", "groups"]
groups_claim = "groups"
auto_redirect = true

[auth.oidc.roles]
nas-admins = "admin"
nas-operators = "operator"
nas-monitoring = "viewer"
```

Use a local test IdP for group mapping, missing claims, expired sessions, wrong issuer and outages. Mapping uses issuer and subject, not email. Authelia, Authentik, Keycloak and Entra ID are potential providers. OIDC is not proof of MFA: enforce MFA at the provider. When storage for the provider's VM is unavailable, recovery must still be possible through a trusted local administrator, never an automatic downgrade.

Use `credential:` references for Apprise and webhook tokens as well. SOPS, agenix, sops-nix, Vault Agent, Bitwarden Secrets Manager, Ansible Vault or `systemd-creds` can provision the protected source without provider-specific code. See [the CLI mock-up](CLI.md) for the service boundary.

## Notification routing

Only Apprise and webhooks are planned as destinations. A destination defines delivery, a rule selects events and a template renders approved fields. Let Apprise handle mail and services such as Signal, Telegram, Discord and Gotify instead of building each connector. A rule can send a separate webhook to n8n or Home Assistant.

```toml
[[notifications.targets]]
name = "homelab"
type = "apprise"
url = "https://apprise.home.arpa"
key = "credential:apprise-key"
tag = "storage"

[[notifications.targets]]
name = "automation"
type = "webhook"
url = "https://n8n.home.arpa/webhook/nas"

[[notifications.rules]]
name = "Critical storage events"
events = ["pool.degraded", "disk.failed"]
targets = ["homelab", "automation"]
cooldown = "15m"
repeat = "6h"
```

Example MiniJinja message for a pool event:

```text
{{ severity }} · {{ hostname }}
Pool: {{ pool.name }} ({{ pool.health }})
Time: {{ timestamp }}
{{ message }}
{{ dashboard_url }}
```

Preview with synthetic data. Missing fields or invalid templates should be reported before activation. Show an event-by-target matrix and distinguish delivery tests, incident reminders, retries and recovery notices. Accept events from ZED, systemd and scripts through `zino notify` even if `serve` is stopped.

## Proxmox: keep data traffic off the API

Install a small adapter on the PVE nodes, not a hypervisor stack on the NAS. Verify the supported plugin schema and Perl adapter requirements against the targeted PVE version. Prefer built-in NFS where adequate. Compare the plugin with existing SSH-based ZFS over iSCSI before duplicating transport logic.

Example storage definition: `nas01-vm`, HTTPS endpoint, token restricted to `tank/proxmox`, selected nodes, iSCSI transport, volume block size, compression inheritance and thin provisioning. A disk request provisions a zvol and target mapping. Grow changes volume size; snapshot, clone and rollback require dependency checks. Deletion must validate detachment and remove the correct mapping before destroying a volume. Existing guest traffic goes directly to Linux LIO or, later, `nvmet`. Warn that uninstalling Zino removes API-driven management, even if an existing kernel export remains usable.

## Static configurator and local setup

Use the same generated `schema.json`, feature descriptions and versioned TOML presets for both flows. On GitHub Pages, offer **Build your NAS** and **Install**, with instructions for [running it without installing](../README.md#try-the-preview). A link such as `/configurator/#preset=proxmox&theme=gruvbox` should contain only public preset names. No network request should carry the visitor's settings. Generate per-distribution package instructions, sample TOML, proxy snippets, OIDC redirects and systemd drop-ins in the browser. Output placeholders for all secrets. Do not pipe downloaded configuration directly into an installer.

The local wizard adds capability detection, validation against existing state, conflict reporting, identity and notification tests and a reviewed apply step. Detect the actual network backend (for example NetworkManager or systemd-networkd), resolver and time service (for example systemd-timesyncd or chrony); never require a migration merely to enable the UI.

## Optional diagnostics and MCP

- **Disabled by default.** No required AI service or external model. A local `zino mcp` process could use stdio and the normal application policy.
- **Read only:** `get_pool_health`, `get_dataset_properties`, `get_arc_stats`, `get_io_latency`, `get_disk_health`, `get_zfs_events`, `get_task_history`, `get_metrics_range` and `analyze_configuration` expose scoped, sanitized evidence.
- **Diagnostics:** `run_trace` accepts only reviewed profiles with tracepoint, device, memory, output and duration limits. Expose trace status and results through the task panel.
- **Assisted administration:** `propose_change` prepares a normal plan, not a write. Exclude destructive actions, disabling synchronous writes, arbitrary commands and generated BPF scripts. Offer **Reject**, **Apply** and **Apply and monitor** to the authorized human, not to the model.

Example: a latency spike overlaps a scrub and replication. Show queue times, drive health, network and configuration changes on one timeline. Suggest separating schedules and comparing metrics before and after the approved change. A correlation is not proof of cause. The same investigation must be possible without MCP.
