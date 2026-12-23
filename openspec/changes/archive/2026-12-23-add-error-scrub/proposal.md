# Scrub only the damaged files

**Status: implemented for [0.4](../../../../ROADMAP.md#04--interface-and-native-file-sharing), merged and archived.** See the [evidence](evidence.md). Follows the [rebuilt interface](../2026-12-23-rebuild-interface/proposal.md).

## Why

After a file with data errors was restored or its disk repaired, only a full scrub used to show whether the pool is clean. On large pools that takes a day. OpenZFS 2.2 can read just the blocks with known errors.

## What Changes

- Say on the pool page that a pool lists data errors, and offer **Scrub damaged files** while no other scan runs or is paused.
- Let the helper run `zpool scrub -e` ([ADR 0039](../../../../docs/decisions/0039-error-scrub-in-the-helper.md)), and add `zino plan scrub errors`.
- Not in this change: progress, pause and stop of an error scrub, because the JSON of `zpool status` does not describe it, and the list of damaged files.

## Capabilities

### Modified Capabilities

- `maintenance-controls`: [Scrub of damaged files](specs/maintenance-controls/spec.md).

## Impact

One more operation in the existing plan and helper. The observed state gains whether the pool lists data errors. See the [tasks](tasks.md).
