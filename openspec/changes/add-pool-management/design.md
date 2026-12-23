# Pool management design

**Proposed for review.** Reuse the review, plan and helper path of the [dataset changes](../archive/2026-12-20-add-dataset-changes/design.md) and the [typed confirmation](../../specs/explorer-access/spec.md#requirement-typed-confirmation-for-destructive-plans) of the dataset lifecycle. Grants follow [ADR 0024](../../../docs/decisions/0024-pool-and-disk-grants.md).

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

## Probe results

Probed with [`pools-probe.sh`](../../../tests/vm/README.md#probe-pools-and-disks-by-hand) on two virtual machines with 16 blank SCSI disks. Every row holds for both unless it names one. No result comes from real hardware.

| Guest          | Kernel                 | OpenZFS | util-linux | sudo           |
| -------------- | ---------------------- | ------- | ---------- | -------------- |
| Debian 13      | `6.12.122+deb13-amd64` | 2.3.9   | 2.41.5     | sudo 1.9.16p2  |
| Ubuntu 26.04.1 | `7.0.0-48-generic`     | 2.4.1   | 2.41.3     | sudo-rs 0.2.13 |

The OpenZFS commands gave the same exit codes and the same messages on both. Only the sudo results differ.

### Disk evidence

| Question              | Observation                                                                                                                                                                                                                                                                                                                     |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `lsblk` columns       | The planned command fails: `unknown column: HOLDERS`. Without it, `alice` and root get the same JSON. Holders appear as children and in `/sys/block/*/holders`. `WWN` and `TRAN` are null on these disks.                                                                                                                       |
| System, boot, swap    | `alice` sees `/`, `/boot/efi` and `[SWAP]` as mountpoints below the whole disk, and swap also in `/proc/swaps`. Swap on a zvol appears on `/dev/zd0`. Kernel names moved between boots: the system disk was `sda` and later `sdc`.                                                                                              |
| Signatures as `alice` | `blkid -p` and `wipefs -n` fail with permission denied. `blkid -p` exits 2 both then and for a blank disk, so its exit code proves nothing.                                                                                                                                                                                     |
| Disks that look blank | After the first 10 MiB of a former pool disk were zeroed, `lsblk` and `blkid -p` as root reported nothing; `wipefs -n` still found the backup GPT. A device-mapper target on a disk without a signature is visible only as a holder. The remains of a backup GPT escaped even `wipefs -n`, but `zpool create` refused the disk. |
| Stale udev data       | `lsblk` shows what udev last recorded. With udev events held back, a new ext4 stayed invisible to `lsblk` while `blkid -p` found it.                                                                                                                                                                                            |
| In use                | Opening the disk as root with `O_EXCL` failed with `EBUSY` for the system disk, swap, a mounted filesystem, LVM, device-mapper, MD and pool members including a spare. It succeeded for unmounted filesystems, exported pools and destroyed pools.                                                                              |
| Pool members          | `zpool status -jP` as `alice` lists members by path, spares in a separate `spares` object. On other disks the `zfs_member` partition gives the pool name as `LABEL` and the pool GUID as `UUID`, also for destroyed pools.                                                                                                      |

An unprivileged reader has enough evidence to protect the system, boot and swap disks and imported members. It cannot prove that a disk is blank or see importable pools. No guest had its root filesystem on ZFS.

### Disk identity

| Event                         | What changed                                                         | What stayed                                                                                              |
| ----------------------------- | -------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------- |
| Another disk in the same slot | `lsblk` `SERIAL`, udev `ID_SCSI_SERIAL`, sysfs `vpd_pg80`, `diskseq` | By-id name, udev `ID_SERIAL` and `ID_SERIAL_SHORT`, `ID_PATH`, size, model and on Debian the kernel name |
| Same disk pulled and returned | `diskseq`                                                            | Everything else                                                                                          |

`/sys/block/*/diskseq` and `vpd_pg80` are readable by `alice`.

### Create and add

| Question                    | Observation                                                                                                                                                                                               |
| --------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Dry run output              | Text only, identical in three runs, names without `/dev/disk/by-id/`. It wrote nothing to the disk.                                                                                                       |
| What `-n` accepts           | One disk twice, also through an alias; a pool name that is taken, reserved or invalid; a missing `compatibility` file; `ashift=9` on a 4Kn disk. As `alice` it also accepts a member of an imported pool. |
| What `-n` refuses           | Too few disks, different sizes, mirrors of different width, a non-empty mountpoint, a disk in use, ext4, LVM and an exported pool. A mirror next to RAIDZ1 passes, because both survive one failure.      |
| Disks accepted without `-f` | An empty partition table and members of destroyed pools; the real command then overwrites them. With `-f` the dry run also accepts ext4, LVM and exported pools.                                          |
| Failure leaves traces       | `zpool create` with a non-empty mountpoint, `add` with a wrong sector size, `replace` with a smaller disk and `attach` with a 4Kn disk all failed after writing a new partition table.                    |
| Default `ashift`            | 9 for 512-byte disks, 12 for 512e and 4Kn. A 4Kn disk cannot join a RAIDZ VDEV with `ashift=9`. `add` refuses disks with 4096-byte physical sectors in a pool with `ashift=9`, but its dry run does not.  |
| Capacity                    | `available` was 92.0 % of the raw formula for mirrors and 95.2 to 95.6 % for RAIDZ on 10 GiB disks. Mixed sizes match the smallest member.                                                                |

### Import and mount

| Question         | Observation                                                                                                                                                                                                                                                                                        |
| ---------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Scan             | Needs root; `alice` gets `cannot discover pools`. There is no `-j`. The order of pools changes between scans. 16 disks took under 0.2 s.                                                                                                                                                           |
| Same name twice  | Import by name refuses. By GUID it works, unless the name is imported; then only a new name helps.                                                                                                                                                                                                 |
| Missing devices  | A degraded mirror imports without a question. A RAIDZ1 without two disks refuses and advises to destroy the pool.                                                                                                                                                                                  |
| Another host     | Neither distribution creates `/etc/hostid`, so the host ID is 0 and labels carry none. A pool that was never exported then imports without `-f` or any warning. With only the reader's ID set, the scan shows no warning, but the import refuses. If the label carries another ID, both report it. |
| Import with `-N` | Mounts nothing and shares nothing.                                                                                                                                                                                                                                                                 |
| `zfs mount`      | Mounts over a non-empty directory and follows a symlink, both without a warning, because `overlay=on` is the default. With `overlay=off` it refuses. A locked key, `canmount=off`, `legacy` and `none` exit 1 with a reason; `noauto` mounts.                                                      |
| Order            | A parent mounted after its child hides the child, and both still report `mounted=yes`.                                                                                                                                                                                                             |
| Shares           | `zfs mount` does not activate `sharenfs`; `zfs share` does.                                                                                                                                                                                                                                        |

### Export

| Consumer                     | Result of `zpool export`                                                                     | Seen by `alice` before                                        |
| ---------------------------- | -------------------------------------------------------------------------------------------- | ------------------------------------------------------------- |
| Process in a dataset         | Refused, but other datasets were already unmounted and stayed so                             | No; `fuser` shows root's processes only to root               |
| NFS client with an open file | Refused, but the share was already withdrawn                                                 | `/var/lib/nfs/etab` yes; `exportfs -s` and the client list no |
| Mounted or opened zvol       | **Hangs in the kernel** and ignores `SIGKILL`; continues when the consumer closes the volume | Mount yes, open file no                                       |
| Swap on a zvol               | **Hangs for good.** `swapoff` then fails too, and only a reset helped                        | `/proc/swaps` yes                                             |
| Running scrub                | Succeeds; the scrub continues after import                                                   | Yes                                                           |

### Device operations

| Question                     | Observation                                                                                                                                                                                                   |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Last healthy copy            | `offline` (exit 1) and `detach` (exit 255) refuse with `no valid replicas`, also with a faulted or resilvering partner. RAIDZ1 refuses a second `offline`; `detach` applies only to mirrors and replacements. |
| Redundancy during a resilver | The pool and every member read `ONLINE` although one copy is incomplete. Only `scan_stats` shows it.                                                                                                          |
| End of a replacement         | The scan is `FINISHED` and the pool `DEGRADED` until the old member disappears moments later.                                                                                                                 |
| `online` on a swapped disk   | Exit 0 with a warning; the member stays `REMOVED`.                                                                                                                                                            |
| GUIDs                        | Detaching a mirror down to one disk gives that disk the GUID of the former mirror.                                                                                                                            |
| Old members                  | Detached and replaced disks keep their partition table and signature.                                                                                                                                         |
| Pulled disk                  | `REMOVED` within seconds, and an automatic resilver after its return. When the same member of an idle pool was pulled a second time, it stayed `ONLINE`, even with another disk in its slot, until a scrub.   |
| RAIDZ expansion              | `attach` to `raidz1-0` by name works. Expansion needs all members online and allows one at a time; replace, offline, scrub and export work meanwhile. A scrub starts at the end.                              |
| Expansion as a task          | `status -jpt` reports it in `raidz_expand_stats`, separate from `scan_stats`. The current task reading ignores it. It finished below 100 % of `to_reflow`.                                                    |
| Capacity afterwards          | Three to four disks gave 85 % of the raw formula instead of 95.5 % for a new pool.                                                                                                                            |
| Reset during a resilver      | Starts again from zero with the same `start_time`.                                                                                                                                                            |
| Reset during an expansion    | Continues at the same byte with the same `start_time`.                                                                                                                                                        |

### Sudo

The rule named `helper --pool tank --disk PATH`. Both refused a missing, extra, reordered, shortened or extended argument, `--pool=tank`, `/dev/sdX`, a partition, and `..` or `//` in the path. Two disks must come in the order of the rule.

| Rule or call                           | sudo 1.9.16p2                                                              | sudo-rs 0.2.13                       |
| -------------------------------------- | -------------------------------------------------------------------------- | ------------------------------------ |
| Several arguments passed as one string | **Allowed**; the program receives different arguments                      | Refused                              |
| `*` in the disk path                   | **Allowed** any further `--disk /dev/sda --pool other` and `/../../../sda` | Rule rejected by `visudo`            |
| Regular expression                     | Works, refuses extra arguments                                             | Rule rejected                        |
| `:` in a by-id name                    | Must be written `\:`                                                       | Must be written `\:`                 |
| Pool name with a space                 | `my\ tank` allows one or two arguments                                     | `my\ tank` allows only two arguments |

### SMART

`smartctl -j -H -A` took about 20 ms. As root it exited 0 with `smart_status.passed: true` and a temperature of 0, although `smartctl -i` reports `smart_support.available: false`. There were no attributes. `alice` gets exit 2 and permission denied.

### Answers to the open questions

- **Same name:** a refusal is enough for safety. Importing under a new name works natively and can follow later.
- **`smartctl`:** `serve` cannot run it. If 0.6 has it, run it in the helper for granted disks and read `-i` as well. Otherwise leave it out. How it behaves on real disks is unknown.
- **`zpool create -n`:** the layout text is stable enough to compare. It is no proof that the command is valid or the disk free, least of all without root. Run it in the helper right before the real command, because it catches a non-empty mountpoint before the disk is partitioned.

### Not probed

Real disks, USB bridges, multipath, WWNs, SMB shares, a root filesystem on ZFS, multihost protection and disks shared by two hosts.

## Changes proposed after the probes

For the maintainer to decide, ordered by safety. Nothing above or in ADR 0024 has been changed.

1. **Export:** refuse while any zvol of the pool is swap, mounted, open or held, and check again in the helper right before the command. A hung export would also block every later write under [ADR 0030](../../../docs/decisions/0030-native-writes-run-to-completion.md). State in the preview that a refused export can leave datasets unmounted and shares withdrawn, and report the state afterwards.
2. **Blank disks:** let only the helper call a disk blank, with an exclusive open, `wipefs -n`, holders, mounts, swap, imported members and an import scan. `serve` shows "no use found" at most. Drop `HOLDERS` and `blkid -p` from the evidence. The "without a helper" in the disk inventory requirement needs the same limit.
3. **Identity:** require a serial or WWN and refuse a disk without one. Add `diskseq` for the time between preview and write. Never derive the serial from the by-id name.
4. **Sudo:** let ADR 0024 forbid wildcards, name the escape for `:`, and require the helper to reject any argument it does not know exactly. Sort order and pool names with spaces need a rule too.
5. **Another host:** do not rely on the host ID or on the native refusal. Require typing the name for every pool whose label is not marked as exported.
6. **Never use `-f`** for create, add, attach and replace.
7. **Mounting:** check directories, symlinks and hidden children in Zino, mount parents first, and decide who runs `zfs share`, because mounting alone does not bring shares back.
8. **Failed operations:** say that a failed command can leave a partition table. The disk is then protected until the operator runs `wipefs`. Run the dry run and all size and sector checks first. The same applies to detached and replaced disks.
9. **Redundancy:** count a member as healthy only without a running resilver, and read the state again after each command instead of trusting exit 0 or old GUIDs. Say that `ONLINE` can be outdated for an idle pool.
10. **Import scan:** needs a read request to the helper, which the design does not have yet.
11. **`ashift`:** use at least 12 by default, because a pool with `ashift=9` refuses later VDEVs and RAIDZ members with 4096-byte sectors.
12. **SMART:** treat `passed` as unknown unless SMART support is available.
13. **Expansion:** add a task kind, do not expect 100 %, and give its own capacity estimate.

## Open questions

- Does import of a pool with the same name as an imported one need a rename option in 0.6, or only a refusal?
- Should `smartctl` run through the helper for granted disks only, or not at all in 0.6?
- Is `zpool create -n` output stable enough to compare with the plan, or only a check that the layout parses?
