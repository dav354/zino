# Vision

**Build your perfect NAS. Keep it yours.**

Imagine a Debian machine that has run for five years. Its pools predate the dashboard, some shares come from Ansible, and an administrator still starts scrubs over SSH. Installing zfsui should make that machine easier to understand without migrating it to a new source of configuration. Removing zfsui should be equally uneventful.

## Who benefits

- **Homelab and Debian administrators** want one place to inspect storage and long-running work without giving up the terminal. The offline case matters: an outage is exactly when a local console must still work.
- **Proxmox operators** want a dedicated storage server, visible dependencies and eventually narrowly delegated volume management. They do not need another hypervisor.
- **Small offices and their IT providers** need understandable permissions, evidence that maintenance ran and a way to recover after losing the system disk.
- **People learning ZFS on Linux** need good defaults and explanations without a second vocabulary. Installing Debian and choosing who administers it are prerequisites. Building an appliance for someone who has never managed a server is not the goal.

## Promises worth testing

| Promise                       | Evidence we should be able to show                                                                                                                        |
| ----------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Existing systems first        | Open an imported pool without migration. Identify external shares without rewriting them.                                                                 |
| SSH and the UI are peers      | Start a scrub over SSH, see it in the bottom panel, restart the UI and rediscover it.                                                                     |
| Changes are explainable       | Review the effective value, origin, diff, impacted resources and native operation. A concurrent edit stops the plan.                                      |
| Removal is safe               | Uninstall the management layer, reboot, mount the shares from another machine and observe native timers still running.                                    |
| Operators choose integrations | Start with ZFS alone. Bring an identity provider, reverse proxy, notifications, monitoring and backup tools independently.                                |
| Offline by default            | No registration, telemetry, mandatory cloud, license server, CDN assets or unsolicited updates. Optional remote services do not become core dependencies. |

## Measure the footprint

Aim for a release binary under 50 MB and idle memory under 50 MB on a small installation with optional diagnostics off. These are targets, not measurements. Report the architecture, enabled features and workload alongside results. Keep advanced monitoring and assisted diagnosis optional within the same product, not separate editions.

## Product boundary

The core is storage administration: OpenZFS, SMB, NFS, relevant users and permissions, maintenance, observability and a deliberately small set of host controls. Use the installed OS for scheduling, service management, credentials and logs. A documented API gives other tools access without letting plugins run inside a privileged process.

Do not build an OS installer, package manager, container or VM manager, app store, cloud control plane, firewall, router, DNS server, VPN, certificate authority, identity provider, secrets vault or general monitoring platform. A storage client running in Proxmox is relevant; managing that client's virtual CPUs is not.

## How to show the difference

The useful comparison is not who has the most ZFS screens. Compare the same workflow in a CLI, Cockpit with file-sharing modules, a focused tool such as [WebZFS](https://github.com/webzfs/webzfs) or [dumpstore](https://github.com/langerma/dumpstore), and an appliance such as TrueNAS. Also watch ZNAS, ZfDash, Poolsman, FreedomNAS, OpenMediaVault and rynas for design ideas. Do not claim exclusivity or publish a feature comparison without checking current releases.

The first public demonstration can show a read-only dashboard and an external scrub. The full demonstration needs sharing and history: start with manually configured SMB and NFS, add a separate share through the UI, modify another over SSH, inspect both diffs, then remove zfsui and reconnect from a client. That sequence tests the product better than a gallery of screenshots.

[Roadmap and release gates](ROADMAP.md) · [Feature catalogue](docs/FEATURES.md) · [Interaction design](docs/UX.md)
