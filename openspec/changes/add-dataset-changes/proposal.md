# Create snapshots and change dataset properties

**Status: proposed for [0.3](../../../ROADMAP.md#03--controlled-zfs-writes) after [maintenance controls](../../specs/maintenance-controls/spec.md). Scope agreed and [native probe](../../../tests/vm/README.md#dataset-writes-for-03) complete. The [design](design.md) still needs implementation approval.**

## Why

Snapshots and property changes are the most common dataset writes. They test the plan preview where it matters most: inherited values, local overrides and settings that only affect new writes.

## What Changes

- Enable dataset writes only for an [explicit subtree](../../../docs/decisions/0023-dataset-write-scope.md). Keep the existing helper command limited to pool maintenance.
- Create a single snapshot or snapshot a subtree. Preview every name and show the result with native creation times in the dataset inventory.
- Set or inherit `compression`, `atime` and `recordsize` where applicable. Set or clear `quota` and `reservation` with `none`, never by inheritance. Show the effective value and source before and after the change, affected descendants and effects on existing data or available space.
- Not in this change: destroy, rollback, clones, renames, mounts, encryption keys, delegated permissions with `zfs allow` and the CLI.

## Capabilities

### New Capabilities

- `dataset-changes`: [Snapshots and property changes with inheritance preview](specs/dataset-changes/spec.md).

### Modified Capabilities

- `explorer-access`: [Startup options and write enforcement](specs/explorer-access/spec.md).
- `write-helper`: [Subtree grant and independent validation](specs/write-helper/spec.md).
- `zfs-inventory`: [Snapshot names and creation times](specs/zfs-inventory/spec.md).

## Impact

New helper option, typed dataset requests, native queries and dataset page forms. No new runtime dependency or public write API. See the [remaining work](tasks.md).
