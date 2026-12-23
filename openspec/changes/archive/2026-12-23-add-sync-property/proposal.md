# Change `sync` in the browser

**Status: implemented for [0.4](../../../../ROADMAP.md#04--interface-and-native-file-sharing), merged and archived.** See the [evidence](evidence.md). Follows the [rebuilt interface](../2026-12-23-rebuild-interface/proposal.md).

## Why

Operators set `sync` for databases, virtual machines and NFS, and need to see what `disabled` risks. Until now the page neither shows nor changes it.

## What Changes

- Show `sync` with its source and offer it in the property dialog and under **Advanced** when creating a dataset.
- Warn in the review, in the browser and in `zino plan`, when the result is `disabled`.
- Let the helper set and inherit `sync` within the dataset grant ([ADR 0038](../../../../docs/decisions/0038-sync-in-the-dataset-grant.md)).
- Not in this change: log devices, `logbias` and facts about power-loss protection.

## Capabilities

### Modified Capabilities

- `dataset-changes`: [Synchronous writes](specs/dataset-changes/spec.md).

## Impact

One more property in the existing plan, helper and form. The guest captures of the property query are taken again. See the [tasks](tasks.md).
