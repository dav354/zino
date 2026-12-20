# 0024. Grant pool and disk operations by explicit name

**Status:** Proposed

## Context

[ADR 0023](0023-dataset-write-scope.md) limits dataset writes to a subtree named on the helper's command line. Pool operations reach further: creating a pool or adding a device erases disks, exporting a pool stops every consumer and replacing a device can lose redundancy. One wrong device path can destroy the system disk. A sudoers rule must be able to name exactly what the operator may touch.

## Decision

Keep `sudo zfsui helper` and `--datasets` as they are. Add two repeatable options, each matched literally by sudoers:

- `--pool NAME` allows export, device replacement, online and offline, attach and detach, adding a VDEV and RAIDZ expansion on that imported pool, and import of an exported pool with that name. At startup and before each write, bind an imported pool to its name and GUID. An importable pool is bound to its GUID when the operator reviews the import.
- `--disk /dev/disk/by-id/ID` allows that whole disk to become a member of a granted pool, by creation, replacement, attach, add or expansion. Accept only `by-id` paths that resolve to a whole disk. At startup record the resolved device and its serial or WWN, and check them again before each write.

A pool is created only with both a `--pool` for the new name and a `--disk` for every member. Regardless of the flags, refuse a disk that holds a mounted filesystem, the root or boot filesystem, swap, a member of another pool, an LVM, MD or device-mapper holder or any partition table or filesystem signature. zfsui never wipes a disk.

## Alternatives

- One `--storage-admin` switch is simpler but turns a narrow sudo rule into control over every disk.
- Accepting `/dev/sdX` names is shorter, but they move between boots and hot swaps.
- Wiping signatures inside zfsui would make the most dangerous step a single click. The operator does it with `wipefs` outside the browser.

## Consequences

The operator lists every disk in sudoers before using it, and restarts the helper to change grants. Disk identity is only as strong as the serial or WWN a controller reports; virtual disks need explicit serials in the lab. Operations on a granted pool can still affect datasets outside any `--datasets` grant, which the preview must show. A disk removed and replaced by another under the same by-id path no longer matches its recorded identity.

Keep this decision proposed until the [pool management change](../../openspec/changes/add-pool-management/design.md) has guest evidence for the literal sudo matching, disk identity checks and system disk refusals.
