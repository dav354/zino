# Upgrade pools

**Status: approved on 2026-12-30.** It builds on [ADR 0055](../../../docs/decisions/0055-pool-upgrade-grant.md).

## Why

After an update of OpenZFS `zpool status` suggests an upgrade. Zino shows the features but offers no way to enable them and does not explain what follows.

## What Changes

- **Upgrade pool** in the menu of a pool that lacks supported features.
- **A review** with the features, the oldest OpenZFS that can then still import the pool, and a warning for a boot pool.
- **Feature table**: what a feature is for, and that it cannot be turned off again.

Not in this change: single features, the property `compatibility` and a reminder.

## Capabilities

### Modified Capabilities

- `zfs-inventory`: [Features that can be enabled](specs/zfs-inventory/spec.md).
- `dataset-changes`: [The upgrade](specs/dataset-changes/spec.md).
- `write-helper`: [The grant](specs/write-helper/spec.md).

## Impact

One helper option and one operation. See the [tasks](tasks.md).
