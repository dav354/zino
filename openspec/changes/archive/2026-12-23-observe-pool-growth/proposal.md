# Show RAIDZ expansions, checkpoints and data errors

**Status: implemented for [0.4](../../../../ROADMAP.md#04--interface-and-native-file-sharing), merged and archived.** See the [evidence](evidence.md). Follows the [rebuilt interface](../2026-12-23-rebuild-interface/proposal.md). Starting an expansion or a checkpoint stays part of [pool management](../../add-pool-management/proposal.md).

## Why

An expansion runs for hours or days and was missing from the task panel. A forgotten checkpoint keeps all freed space and makes ZFS refuse to expand, attach or remove devices. A pool with damaged files can still be `ONLINE`, so the dashboard showed no problem.

## What Changes

- Follow a RAIDZ expansion as a task in the browser, the API and `zino tasks`.
- Name a checkpoint, its age and the space it holds on the pool page and the dashboard.
- Name data errors on the dashboard.

## Capabilities

### Modified Capabilities

- `task-observation`: [RAIDZ expansion](specs/task-observation/spec.md).
- `explorer-ui`: [Checkpoints and data errors](specs/explorer-ui/spec.md).

## Impact

The status reading that already serves the tasks gains three facts. No new command runs and the helper is not involved. See the [tasks](tasks.md).
