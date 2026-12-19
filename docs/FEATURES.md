# Feature catalogue

This is a catalogue of intended workflows, not a list of working features. The [roadmap](../ROADMAP.md) places each area in time. The [baseline specs](../openspec/specs/) describe what works today, including the read-only explorer and [task observation](../openspec/specs/task-observation/spec.md). [UX](UX.md) covers interaction details.

## Inspect an existing NAS

Start with pool health, then drill into a filesystem or zvol to inspect space, mount or volume information and compression. Use the [inventory scenarios](../openspec/specs/zfs-inventory/spec.md) to check property origins and discovery outcomes.

The dashboard grows with capability detection: ARC, temperatures, SMART, network, utilization, recent faults and active scrubs or resilvers. The proposed demo fixture contains two pools, twelve HDDs, four NVMe devices, simulated SMART, a failed drive, running scrub, example shares and metrics as the relevant views arrive.

## Follow a task across sessions

Compare a scrub started over SSH, a scheduled TRIM and a UI-initiated replication in the [task panel](UX.md#follow-work-without-losing-context). After a host restart, check which operations actually resumed.

| Kind                 | Authority                               | Examples and controls                                                                      |
| -------------------- | --------------------------------------- | ------------------------------------------------------------------------------------------ |
| Native storage       | OpenZFS                                 | Scrub, TRIM, resilver. Show progress; expose only supported pause, resume or stop actions. |
| Managed process      | OS service manager                      | Replication, long copy or SMART jobs. Track the service independently of the HTTP session. |
| Short operation      | Validated operation result plus re-read | Create a dataset, change a property or reload Samba. Keep success and failure visible.     |
| External integration | Authorized service and event source     | A backup job or UPS test shares the panel without receiving storage administration rights. |

## Manage storage safely

- **Pools and devices:** show stable disk identities, health, import candidates, redundancy, allocation classes and known consumers. For creation, export, replacement or expansion, exclude protected devices and explain failure tolerance, irreversible steps and resilver impact. Bay maps and locate lights need hardware validation.
- **Filesystems and volumes:** create children or zvols, compare inherited settings, set or restore inheritance and preview recursive effects. Explain the difference between quota, reservation and physical capacity. Distinguish locked encryption roots from missing mounts. Keep keys out of history.
- **Snapshots and clones:** list, schedule, compare, clone and expire. Before rollback or deletion identify newer snapshots, holds, dependent clones and replication needs. For recovery, prefer browsing or copying a file to a separate destination over rolling back a whole dataset.
- **Space analyzer:** separate live data, descendants, snapshots and refreservations. Explain why deleting a file may not free space, which snapshots still reference blocks and which clones block deletion. Use `usedby*` properties and evaluate native dry-run estimates in disposable guests. Estimate reclaimable space for the selected set, not the sum of overlapping estimates. Highlight growth and projected exhaustion only with sufficient history.
- **Dependency map:** trace disk → VDEV → pool → dataset → share, VM volume or job. Show which relationships are observed, inferred or missing. A disconnected PVE client is not proof that no VM uses a disk.

## Share files without taking over configuration

Discover Samba definitions, NFS exports and native ZFS sharing properties. Compare configured shares with effective services and active clients. A **Managed** share comes from an owned fragment, **External** is view-only and **Conflict** needs review. Show invalid or shadowed definitions rather than flattening them. Adoption requires a separate proposal showing what the administrator must move or remove. Do not silently duplicate a share already provided by ZFS.

Check the expected dataset identity at the mountpoint before activating an export. For NFS, inspect the native `mountpoint` export guard to prevent an export after a failed mount on reboot. Show filesystem permissions, POSIX ACLs, user/group IDs, protocol restrictions and SMB sessions together. Test access from another machine, including a denied user. Use Samba's `shadow_copy2` VFS module for Windows Previous Versions where supported. Reuse an existing snapshot schedule or propose a dedicated one.

## Maintain the host

Prefer installed scrub and TRIM timers. Show upcoming and last runs, persistent scheduling, missed runs, conflicting jobs, snapshot retention and SMART self-tests. Use native executables so essential maintenance survives removal. Separate status from control: show networking, resolver, time sync, relevant services, kernel and module versions. Only enable changes for a supported backend and with a recovery path. Before any network edit, arm an independent rollback timer and revert if the administrator cannot reconnect and confirm. If that cannot be guaranteed, offer status only. Hostname, service reload, shutdown and reboot require their own permissions.

**NAS Doctor** should explain findings, their evidence and suggested next steps, not apply tuning. Check pool redundancy and capacity, age of scrubs and replication, disabled sync on VM storage, duplicate timers, SMART coverage, snapshot retention, unprotected export paths, unverified backups and untested key recovery. A missing optional tool is a capability gap, not a failed pool.

## Notify the right person

Route events from OpenZFS/ZED, SMART, tasks, login failures, configuration changes and extensions by severity, category and resource. Separate target definitions from rules and templates. A sample policy sends a degraded pool to Apprise and email immediately, a successful scrub to a webhook digest, and recovery to the same people who saw the failure.

Consider journald, sendmail, SMTP, webhooks, Apprise API or CLI, ntfy and MQTT. Include a test action, bounded retries, deduplication, repeat intervals, quiet hours, maintenance windows, summaries, recovery messages and delivery history. Show failed delivery separately from the triggering incident. A proposed `notify` mode accepts structured input from scripts or services without a running browser or web server. A separate heartbeat timer can alert an external Healthchecks-style service when the entire NAS stops responding.

## Reconstruct configuration and recover data

| Question                                  | Appropriate evidence                                                                                                                   |
| ----------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| What changed yesterday?                   | Local Git diff of allowlisted configuration, sanitized topology and property snapshots; timestamp, source and actor when known.        |
| Is configuration backed up?               | Last successful push, remote and branch, queue depth and last error. Local history continues while the remote is offline.              |
| Can I undo this edit?                     | Component-specific restore plan against current state. Preview conflicts, reloads and unsupported reversals.                           |
| Can I recover the files?                  | A real restore from snapshot, replication or separate backup, with a content check. Git does not contain user data.                    |
| Can I rebuild after losing the boot disk? | Tested rebuild procedure, hardware mapping, matching identities and an independently recovered set of credentials and encryption keys. |

Use a private local repository under `/var/lib/zfsui/history/` with a manifest and deterministic exports for system, ZFS, Samba, NFS, schedules and zfsui. Store property origins so that restore does not replace inheritance with local values. Exclude churn such as temperatures, free space, ARC and IOPS.

Capture successful UI and API changes with task, actor and optional comment. Debounce `inotify` events and compare against `zpool history -il` and fresh observations. Use startup and periodic comparisons to recover missed edits; consider APT hooks as in etckeeper. Commit only real diffs. Show **Compare**, **View diff**, **Restore**, **Download** and **Create tag**. Tag known-good points before risky work. A selective restore creates a new commit, never a history rewrite. Use a timer for asynchronous push retries and offer **Test connection** and **Push now**. An optional SSH remote may be any private Git host. Never commit raw `/etc`, password hashes, Samba account databases, API tokens, private keys or ZFS keys, even to a private remote.

A recovery export should describe pools, properties, users and numeric IDs, shares, relevant network settings, timers, module parameters, replication, disk mappings and zfsui settings. Produce an encrypted export and a human-readable rebuild guide that works without zfsui. Restore secrets separately using a tested encrypted procedure that accounts for hardware-bound credentials. Keep the recovery key off the NAS. A diff may restore a property or an export, not an erased pool, destroyed snapshot or generally a VDEV expansion.

For replication, distinguish the last sent snapshot, last completed transfer, last successful restore test and last scrub. Verify the destination, create a temporary restore or clone, read and check known data, clean up and report exactly what was verified. Neither a green transfer nor a healthy source pool proves recovery.

## Diagnose without an always-on monitoring stack

1. **Local:** sample ZFS and ARC counters, IOPS, latency, throughput, queue depth, CPU/memory/I/O pressure, NICs, SMART, Samba sessions and NFS statistics. Correlate with journal and ZFS events. Avoid one collector per browser.
2. **Optional history:** trial bounded retention such as one-second samples for 15 minutes, ten-second for six hours, one-minute for two days, quarter-hour for 30 days and hourly for a year. Measure overhead first. Offer Prometheus scraping and OTLP export instead of requiring a database.
3. **On demand:** allowlisted profiles for block and filesystem latency, slow disks, process I/O, TCP retransmits, NFS, scheduler delay and sync writes. Restrict devices, duration and output. A flight recorder might preserve ten minutes before and five after an incident; tracing can only start after a trigger unless already active.

Use `/proc/spl/kstat/zfs/`, `/proc/diskstats`, `/proc/pressure/`, `/sys/class/net/` and `zpool iostat` for continuous samples. Use `smartctl`, `smbstatus` and `nfsstat` for subsystem detail. Inspect latency, queue depth, wait and request-size histograms before requesting a trace. Use `zpool events` and ZED for discrete events. Retain a size-limited ring buffer and correlate incidents with journal entries, tasks and Git diffs on one zoomable timeline.

A support bundle is opt-in. Show an inventory of topology, properties, SMART, versions, logs, metrics, hardware and recent failed tasks. Redact secrets and identifying names, paths, network addresses and device IDs before preview. Permit selective removal, local download and copying a redacted excerpt as Markdown or BBCode. Never upload automatically.

## Choose a setup

Start from a Minimal, Home NAS, Proxmox Storage, SOHO, Observability, Existing Server or Air-gapped preset. Compare [deployment modes](CLI.md) and [integration examples](INTEGRATIONS.md) before customizing it.
