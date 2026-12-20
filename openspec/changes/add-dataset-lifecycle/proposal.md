# Create, remove, recover and encrypt datasets

**Status: proposed for [0.3](../../../ROADMAP.md#03--controlled-zfs-writes) after [CLI previews](../../specs/cli-previews/spec.md). Scope reviewed and [native probe](../../../tests/vm/README.md#dataset-lifecycle-for-03) complete. Implementation needs approval.**

## Why

[Snapshots and property changes](../../specs/dataset-changes/spec.md) cover the safe half of dataset work. Operators still leave the browser to create a filesystem, remove one, roll back or restore a file. The 0.3 exit criterion asks for a restored test file with verified contents and no untested destructive operation.

## What Changes

- Create filesystems and volumes below a granted dataset, with versioned workload presets that propose explicit values and never copy an inherited one.
- Destroy a dataset without descendants, destroy snapshots, create clones and roll back, each with typed confirmation and the dependents that block or are lost.
- Compare snapshots and restore a single file through the helper ([ADR 0025](../../../docs/decisions/0025-file-access-in-snapshots.md)).
- Create encrypted filesystems, load, unload and change keys without storing a secret ([ADR 0026](../../../docs/decisions/0026-encryption-key-input.md)).
- Reset local overrides below a dataset with one recursive `zfs inherit`.
- Show origins, clones and holds in the inventory.
- Everything stays inside the [explicit dataset grant](../../../docs/decisions/0023-dataset-write-scope.md). The grant root itself cannot be destroyed, renamed or rolled back through its own grant.
- Not in this change: renames, promotion, releasing holds, directory restore, overwriting in place, raw or hex keys, key escrow, snapshot schedules and retention (0.5) and multi-user roles (0.5).

## Capabilities

### New Capabilities

- `dataset-lifecycle`: [Create, destroy, clone, roll back, compare, restore and encrypt](specs/dataset-lifecycle/spec.md).

### Modified Capabilities

- `explorer-access`: [Typed confirmation for destructive plans](specs/explorer-access/spec.md).
- `write-helper`: [File access and secret input](specs/write-helper/spec.md).
- `zfs-inventory`: [Dependencies of datasets and snapshots](specs/zfs-inventory/spec.md).

## Impact

New typed dataset requests, helper file access and secret input, new forms and CLI previews for each operation. No new runtime dependency is expected: `openat2` can be declared like the [in-tree PAM binding](../../../docs/decisions/0014-pam-binding.md). A crate such as `rustix` would need an ADR. See the [design](design.md) and [tasks](tasks.md).
