# Preview changes from a terminal

**Status: implemented for [0.3](../../../../ROADMAP.md#03--controlled-zfs-writes), reviewed and archived.** See [test evidence](evidence.md).

## Why

An administrator working over SSH should see what a change would do before opening the browser, and scripts should be able to check whether a change is still possible. The [monitoring commands](../../../specs/monitoring-cli/spec.md) already read the host as the calling user. Applying from the terminal would need a second confirmation path and is not part of 0.3.

## What Changes

- Add `zino plan` for the reviewed operations that exist when it ships: scrub and TRIM, snapshots, and setting or inheriting the five dataset properties. The [dataset lifecycle](../2026-12-23-add-dataset-lifecycle/proposal.md) and [pool management](../../add-pool-management/proposal.md) changes add their operations to it.
- Print the same preview as the browser from the same fresh readings: target, effect, affected datasets, native command and the helper grant Apply would need.
- Read only, as the calling non-root user; never contact the helper, store a plan or write.
- Not in this change: applying from the terminal, JSON output and machine-readable plans. Record CLI apply as a later candidate in the roadmap.

## Capabilities

### New Capabilities

- `cli-previews`: [Read-only plans in the terminal](specs/cli-previews/spec.md).

### Modified Capabilities

- `explorer-access`: [Startup options](specs/explorer-access/spec.md) gain `plan`.

## Impact

Moves preview building out of the web handlers into a shared function used by both. No helper or protocol change, no new dependency. See the [design](design.md) and [tasks](tasks.md).
