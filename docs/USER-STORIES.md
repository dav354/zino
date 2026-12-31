# User stories

These stories describe what the [people Zino is for](../VISION.md#who-benefits) want to do or avoid. They draw on [community research](research/2026-12-nas-community.md) and our own ideas. They are neither direct quotations nor feature commitments. The [roadmap](../ROADMAP.md) sets priorities. [OpenSpec](../openspec/specs/) describes accepted behavior.

## Existing systems first

- **US-001** As a Linux administrator, I want to inspect my existing pools without granting write access, so I can try Zino on a server I depend on.
- **US-002** As a Linux administrator, I want to keep editing configuration over SSH and see the result in the browser.
- **US-003** As an Ansible user, I want Zino to leave my managed files alone, so the next playbook run won't undo my work.
- **US-004** As a NAS owner, I want to remove Zino and reboot without losing access to my data, shares or scheduled maintenance.
- **US-005** As a homelabber, I want to follow a scrub I started over SSH after closing the terminal.
- **US-006** As an administrator, I want to know which privileges, files, services and network connections Zino needs before I install it.
- **US-007** As an administrator, I want to review the native changes and who they affect before I approve them.
- **US-008** As a NAS owner, I want to administer storage locally when the internet is down, especially during recovery.

[Research: keeping the terminal](research/2026-12-nas-community.md#keeping-the-terminal)

## Everyday administration

- **US-009** As an occasional administrator, I want to see what changed since my last visit without reading weeks of logs.
- **US-010** As a NAS owner, I want a regular summary of storage health, maintenance and outstanding problems so I can skip daily dashboard checks.
- **US-011** As a storage administrator, I want to understand why deleting files freed so little space and what I can safely reclaim.
- **US-012** As a NAS owner, I want to know when a pool is likely to fill up so I can plan an expansion.
- **US-013** As someone learning ZFS, I want to understand what a property changes and what it costs before following tuning advice.
- **US-014** As an administrator, I want to see which maintenance jobs already exist and when they last succeeded so I can spot gaps and duplicates.
- **US-015** As an administrator planning a reboot, I want to know which shares may need manual intervention before clients can reconnect.
- **US-016** As an IT provider, I want to leave the next administrator a readable guide to running this server without me.

[Research: maintenance between visits](research/2026-12-nas-community.md#maintenance-between-visits)

## Sharing, permissions and identities

- **US-017** As an administrator, I want to know why a particular user can read a share but cannot save a file, so I can fix the right rule without granting wider access.
- **US-018** As a small office administrator, I want to see everyone who can read or change a directory before I grant another group access.
- **US-019** As an administrator importing storage, I want to identify owners by numeric UID and GID so missing or renamed accounts don't lead me to assign data to the wrong person.
- **US-020** As an administrator of a domain member, I want to use existing directory users and groups without creating local copies.
- **US-021** As an administrator, I want to know which permissions will change on existing files and which only new files will inherit.
- **US-022** As a file server administrator, I want to check access from a client before telling a colleague that a share is ready.

[Research: access to shared files](research/2026-12-nas-community.md#access-to-shared-files)

## Failure detection and maintenance

- **US-023** As a NAS owner, I want to hear about a failed disk even when the web service is stopped, so I can act before a second disk fails.
- **US-024** As an administrator, I want to know when alerts cannot reach me, so I can tell a quiet week from a broken notification channel.
- **US-025** As a homelabber, I want storage alerts to reach the notification system I already check.
- **US-026** As an administrator replacing a failed disk, I want to identify it at the enclosure so I don't pull a healthy member of a degraded pool.
- **US-027** As a storage administrator, I want to know which single hardware failure could take the pool offline despite its redundancy.
- **US-028** As a NAS owner, I want to tell a healthy component from one that nobody could check.
- **US-029** As an administrator, I want to know which workloads depend on a storage resource before taking it offline.

[Research: failures and blind spots](research/2026-12-nas-community.md#failures-and-blind-spots)

## Backup, recovery and migration

- **US-030** As a file server administrator, I want to find and restore a deleted file without rolling back everyone else's work.
- **US-031** As a NAS owner who lost the system disk, I want to rebuild the server with documented native tools even if I can no longer install Zino.
- **US-032** As a backup administrator, I want to see which data I could restore in a test and when, separately from the last successful transfer.
- **US-033** As a backup administrator, I want the destination to retrieve backups without giving the source administrative access to it.
- **US-034** As a backup administrator, I want to keep recovery points on the destination even if someone deletes them on the source.
- **US-035** As a NAS owner, I want to hear about unusual changes to a dataset while I still have older recovery points to investigate.
- **US-036** As an administrator, I want to find data with no known backup policy so I can check for gaps in coverage.
- **US-037** As a TrueNAS administrator considering Debian, I want to identify incompatible properties, permissions and external dependencies before moving my data.
- **US-038** As an administrator of encrypted storage, I want to check that I can recover access to my data without the original host.
- **US-039** As a storage administrator, I want to know which failures could take out both the original and its backup so I can move a copy elsewhere.

[Research: recovery after a failure or a move](research/2026-12-nas-community.md#recovery-after-a-failure-or-a-move)

## Proxmox and existing infrastructure

- **US-040** As a Proxmox administrator, I want to share storage on my existing host without running a VM just for file sharing.
- **US-041** As a Proxmox administrator, I want to distinguish system storage and guest volumes from the datasets I manage myself so I don't change a resource that belongs to the hypervisor.
- **US-042** As a Proxmox administrator, I want to know which guests use a dataset or volume before changing it.
- **US-043** As a Proxmox administrator, I want to know whether guest backups include the data behind bind mounts so I can arrange separate backups where needed.
- **US-044** As a monitoring administrator, I want to collect storage metrics with the tools I already operate.
- **US-045** As a homelabber, I want to run applications on my NAS and keep managing them independently of Zino.

[Research: sharing a host](research/2026-12-nas-community.md#sharing-a-host)

## Power consumption and hardware

- **US-046** As a home NAS owner, I want to check disk health without waking sleeping drives just to refresh a page.
- **US-047** As a home NAS owner, I want to find out why idle disks keep spinning up so I can reduce noise and power use.
- **US-048** As a NAS owner, I want to see the state of my existing UPS and hear about outages while I still have time to respond.
- **US-049** As an administrator, I want automatic UPS shutdown to work even if Zino fails or I remove it.
- **US-050** As a storage administrator, I want to distinguish hardware capabilities the device reports from those I can only infer or cannot verify.

[Research: power and standby](research/2026-12-nas-community.md#power-and-standby)

## Things operators want to avoid

- **NUS-001** Reinstalling or migrating a working server to get a web interface.
- **NUS-002** Losing manual configuration during an update.
- **NUS-003** Keeping two competing copies of the storage configuration in sync.
- **NUS-004** Losing access to data when the management interface fails.
- **NUS-005** Losing maintenance jobs when uninstalling the interface.
- **NUS-006** Granting unrestricted administrative rights just to inspect storage health.
- **NUS-007** Installing a database or monitoring stack for basic storage administration.
- **NUS-008** Depending on the internet or an external account during an outage.
- **NUS-009** Having to adopt another application, container or VM manager.
- **NUS-010** Learning proprietary names for familiar Linux and ZFS concepts.
- **NUS-011** Mistaking a missing reading for a successful health or backup check.
- **NUS-012** Discovering during an outage that a completed backup cannot be restored.
- **NUS-013** Waking idle disks by opening the dashboard.
- **NUS-014** Giving someone access to existing files by creating an account or reusing an ID.
- **NUS-015** Needing the original management software to understand or reproduce a change.
