# Apply properties to existing files

**Status: implemented for [0.4](../../../../ROADMAP.md#04--interface-and-native-file-sharing), merged and archived.** See the [evidence](evidence.md). Follows the [rebuilt interface](../2026-12-23-rebuild-interface/proposal.md).

## Why

New compression or a new record size applies only to new blocks. Existing files keep the old layout until someone copies them by hand.

## What Changes

- Offer to include existing files when changing `compression` or `recordsize`, and to rewrite files at any time.
- Run the work in the helper, show its step in the task panel and let the operator stop it ([ADR 0043](../../../../docs/decisions/0043-work-on-existing-files.md)).
- Not in this change: rebalancing across vdevs as its own assistant, a percentage for `zfs rewrite`, and datasets with children.

## Capabilities

### Modified Capabilities

- `dataset-changes`: [Existing files](specs/dataset-changes/spec.md).

## Impact

New helper operations, one job file beside the helper's socket, and `rsync` as an optional package. See the [tasks](tasks.md).
