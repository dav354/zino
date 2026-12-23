# Destroy several snapshots with one review

**Status: implemented for [0.4](../../../../ROADMAP.md#04--interface-and-native-file-sharing), merged and archived.** See the [evidence](evidence.md). Follows the [rebuilt interface](../2026-12-23-rebuild-interface/proposal.md).

## Why

Snapshots share blocks. Each one alone can free nothing while several together free a lot, so the estimate for a single snapshot does not help an operator who needs space.

## What Changes

- Select snapshots in the table of a dataset and destroy them with one review, one native command and the space they free together.
- Refuse the review when a selected snapshot is gone, because `zfs destroy` skips missing names without an error.
- Not in this change: a selection across datasets, and ranges.

## Capabilities

### Modified Capabilities

- `dataset-lifecycle`: [Several snapshots](specs/dataset-lifecycle/spec.md).

## Impact

The helper gains no rights: it may already destroy each of these snapshots. A selection that does not fit one helper request is refused. See the [tasks](tasks.md).
