# Create snapshots and change dataset properties

**Status: proposed for [0.3](../../../ROADMAP.md#03--controlled-zfs-writes) after [maintenance controls](../../specs/maintenance-controls/spec.md). Scope and design still need review.**

## Why

Snapshots and property changes are the most common dataset writes. They test the plan preview where it matters most: inherited values, local overrides and settings that only affect new writes.

## What Changes

- Create a snapshot of a filesystem or volume, optionally recursive, through the [helper](../../../docs/decisions/0022-foreground-helper.md). The preview lists every snapshot the command will create.
- Set or inherit a small allowlist of properties, starting with `compression`, `atime`, `recordsize`, `quota` and `reservation`. The preview shows current value and source, the new value, which descendants inherit the change and whether it applies only to new writes.
- Not in this change: destroy, rollback, clones, renames, mounts, encryption keys, delegated permissions with `zfs allow` and the CLI.

## Capabilities

### New Capabilities

- `dataset-changes`: [Snapshots and property changes with inheritance preview](specs/dataset-changes/spec.md).

### Modified Capabilities

None specified yet. The design review must cover extending the [write allowlist](../../specs/explorer-access/spec.md#requirement-read-only-enforcement-below-the-browser) and the [helper](../../specs/write-helper/spec.md) beyond pool maintenance.

## Impact

New helper operations and dataset page controls. Design and tasks follow the review of the first 0.3 change.
