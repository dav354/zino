# Manage pools and their devices

**Status: postponed to [0.6](../../../ROADMAP.md#06--pools-change-history-and-recovery), after the managed service. Review the scope again then: grants may come from configuration instead of flags, and device replacement should ship first.**

## Why

Pools and disks are where a mistake costs the most. Operators need to create a pool from fresh disks, move a pool between hosts, replace a failed disk and grow a pool, without guessing which `/dev/sdX` is which. The exit criterion requires refusing attempts against system disks and testing interruption and failure, not only success.

## What Changes

- Grant pool and disk operations with literal `--pool NAME` and `--disk /dev/disk/by-id/ID` helper options ([ADR 0024](../../../docs/decisions/0024-pool-and-disk-grants.md)). Existing helper commands gain nothing.
- List disks with stable identities and why each is unavailable: system, boot or swap disk, mounted, member of a pool, partitioned or carrying a signature.
- Create mirror and RAIDZ pools from granted disks with a deterministic comparison of usable capacity, failure tolerance and expansion limits, typed confirmation and an Advanced section for `ashift`, `compatibility` and `autotrim`.
- Optional hardware checks: SMART health and attributes, mixed sizes, sector sizes and USB bridges, reported as evidence, never as a verdict.
- Mount the datasets of a granted pool as a separate reviewed step after import, and choose a mountpoint when creating a pool.
- Import and export granted pools, showing mounted datasets, shares, swap and other consumers first.
- Replace, offline, online, attach and detach devices, add a VDEV and expand a RAIDZ VDEV; follow resilver and expansion in the task panel.
- Write down the bay of a disk by hand, such as `3` or `top left`, as a user property of its VDEV. It shows on the pool page and in the review of a replacement, together with the [last known serial number](../track-problems/specs/disk-health/spec.md), because the operator has to pull the right disk.
- Trial Ubuntu LTS in the VM matrix.
- Not in this change: destroying pools, removing top-level VDEVs, special, log and cache VDEVs, wiping disks, enclosure maps and locate LEDs, feature upgrades and multi-user roles (0.5).

## Capabilities

### New Capabilities

- `pool-management`: [Disks, layouts, import, export and device operations](specs/pool-management/spec.md).

### Modified Capabilities

- `write-helper`: [Pool and disk grants](specs/write-helper/spec.md).
- `explorer-access`: [Helper startup options](specs/explorer-access/spec.md).

## Impact

New helper options and typed pool requests, disk and import readings, new pages and forms, task observation for RAIDZ expansion. `lsblk` and `blkid` come from `util-linux`; `smartctl` stays optional. See the [design](design.md) and [tasks](tasks.md).
