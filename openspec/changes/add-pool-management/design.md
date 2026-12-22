# Pool management design

**Proposed for review.** Reuse the review, plan and helper path of the [dataset changes](../archive/2026-12-20-add-dataset-changes/design.md) and the [typed confirmation](../add-dataset-lifecycle/specs/explorer-access/spec.md) of the dataset lifecycle. Grants follow [ADR 0024](../../../docs/decisions/0024-pool-and-disk-grants.md).

## Probe the native contract first

In a disposable Debian guest with serial-labelled virtual disks, and later Ubuntu LTS:

- `lsblk -J -b -o NAME,PATH,KNAME,TYPE,SIZE,PHY-SEC,LOG-SEC,ROTA,TRAN,SERIAL,WWN,MOUNTPOINTS,FSTYPE,PTTYPE,HOLDERS` and `/dev/disk/by-id` as `alice`: identity fields, partitions, device-mapper holders, zvols and how the system, boot and swap disks appear.
- `blkid -p` and `wipefs -n` on clean, partitioned and previously pooled disks, as `alice` and root.
- `zpool import` and `zpool import -d /dev/disk/by-id` as `alice` and root: whether scanning needs root, the output without `-j`, duplicate names and pools last used by another host.
- `zpool create -n` for each layout, `zpool add -n`, `zpool status -jpt` during resilver and RAIDZ expansion, and whether expansion is visible in the existing task reading.
- `zpool export` with a busy dataset, an active NFS or SMB share and a swap zvol; `zpool replace`, `offline`, `online`, `attach`, `detach` on mirror and RAIDZ, including detaching the last healthy copy.
- `smartctl -j -H -A` on virtual disks: what is missing, and how long it takes.
- Interrupt a resilver and an expansion by rebooting the guest; record how each resumes.

## Grants and disk identity

At startup the helper resolves each `--disk` link to a whole disk, records the kernel name, serial and WWN, and refuses to start if any link is missing, points to a partition or is listed twice. It never accepts a disk outside its flags. Before each write it resolves the links again and compares the identity. Protection checks run at preview in `serve` and again in the helper: root, boot and swap devices, mountpoints, holders, partition tables, signatures and membership in any imported or importable pool. Missing evidence blocks the disk.

## Layouts

Compute the comparison from sizes alone, deterministically, and show the formula: mirror width, RAIDZ1 to RAIDZ3, usable capacity before metadata and padding, devices that may fail, and what can be added later. A plain stripe is offered only in Advanced and labelled without redundancy. Mixed sizes use the smallest member. `ashift` defaults from the largest physical sector size; `compatibility` defaults to none and can name an installed file under `/usr/share/zfs/compatibility.d`. The operator chooses the mountpoint of the root dataset, by default `/NAME`; the preview refuses an existing non-empty directory. `-m none` is offered in Advanced with a warning: children inherit it and stay unmounted until they get their own mountpoint. Commands use by-id paths after `--`.

## Operations

| Operation                 | Grant                                           | Confirmation                                                 | Native command                                                                                         |
| ------------------------- | ----------------------------------------------- | ------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------ |
| Create pool               | `--pool` for the name, `--disk` for each member | Type the pool name                                           | `zpool create -o ashift=N [-o compatibility=X] [-o autotrim=on] -m MOUNTPOINT -- name layout disks...` |
| Import                    | `--pool` for the name                           | Review; type the name if last used by another host           | `zpool import [-f] -N -d /dev/disk/by-id -- guid name`                                                 |
| Mount datasets            | `--pool`                                        | Review of every mountpoint                                   | `zfs mount -- dataset` for each listed dataset                                                         |
| Export                    | `--pool`                                        | Type the pool name                                           | `zpool export -- name`                                                                                 |
| Replace                   | `--pool`, `--disk` for the new disk             | Review                                                       | `zpool replace -- pool old-guid new-disk`                                                              |
| Offline, online           | `--pool`                                        | Review; type the name if offline removes the last redundancy | `zpool offline -- pool vdev-guid`, `zpool online -- pool vdev-guid`                                    |
| Attach to mirror or RAIDZ | `--pool`, `--disk`                              | Review                                                       | `zpool attach -- pool vdev new-disk`                                                                   |
| Detach                    | `--pool`                                        | Type the device name                                         | `zpool detach -- pool vdev-guid`                                                                       |
| Add VDEV                  | `--pool`, `--disk` for each member              | Type the pool name; adding is permanent for RAIDZ pools      | `zpool add -- pool layout disks...`                                                                    |

Import uses `-N`, so nothing mounts over existing paths unseen. **Mount datasets** is a separate reviewed step: it lists each dataset with `canmount=on`, its mountpoint, locked keys and conflicts such as a non-empty directory, then mounts the listed datasets one by one and reports each result. The result page of an import offers it directly, because shares stay unavailable until then. Export refuses while the preview cannot show consumers. Offline and detach refuse when they would leave a VDEV without a healthy copy. Add refuses a layout with less redundancy than the pool's other VDEVs unless confirmed in Advanced. Resilver and expansion appear as tasks; the plan does not wait for them.

## Open questions

- Does import of a pool with the same name as an imported one need a rename option in 0.6, or only a refusal?
- Should `smartctl` run through the helper for granted disks only, or not at all in 0.6?
- Is `zpool create -n` output stable enough to compare with the plan, or only a check that the layout parses?
