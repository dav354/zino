# Describe datasets and copy commands

**Status: approved on 2026-12-30.**

## Why

After three years nobody remembers what `tank/data2` is for. The answer belongs to the dataset, not into a wiki or a database of Zino. And whoever prefers the terminal has to select the native command in a review by hand.

## What Changes

- **Description:** one line of text at a dataset, stored as the ZFS user property `zino:description`. It shows below the title of the dataset, in lists of datasets and as a hint in the tree. `zfs set zino:description="Family photos" tank/data2` does the same.
- **Copy:** a button at each block of native commands, in reviews, forms and results.

A user property is inherited, but a description of `tank/data2` says nothing about its children. Zino therefore shows it only where it is set or was received, never where it is inherited.

The manual of OpenZFS suggests a reversed domain name as prefix. `zino:` is shorter to type, and another program with that prefix is unlikely.

Not in this change: tags, owners, search in descriptions, descriptions of pools (the root dataset has one), and secrets of any kind, because every account on the host can read properties.

## Capabilities

### Modified Capabilities

- `dataset-changes`: [Description of a dataset](specs/dataset-changes/spec.md).
- `explorer-ui`: [Copy native commands](specs/explorer-ui/spec.md).

## Impact

One more property that `--datasets` may set, with the same review and checks as the others ([ADR 0023](../../../docs/decisions/0023-dataset-write-scope.md)). It stays in the pool after Zino is removed and travels with `zfs send -p`. No dependency. See the [tasks](tasks.md).
