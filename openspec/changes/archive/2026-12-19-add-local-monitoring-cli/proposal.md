# Inspect a host over SSH without starting the web server

**Status: implemented for [0.2](../../../../ROADMAP.md#02--watch-work-happen), reviewed and archived.** See the [scenario evidence](evidence.md).

## Why

An operator checking a running scrub over SSH should not need a browser, a second login or a running `serve` process.

## What Changes

- `zfsui status` prints OpenZFS versions and imported pool health and space.
- `zfsui tasks` lists currently observable work, native terminal states and recent maintenance history. `zfsui tasks follow` keeps reporting changes until interrupted.
- Reuse the native readers under the [local account](../../../../docs/decisions/0019-local-monitoring-cli.md). No remote client, write controls, `doctor` or stable scripting format.

## Capabilities

### New Capabilities

- `monitoring-cli`: [Local status, task listing and follow](specs/monitoring-cli/spec.md).

### Modified Capabilities

- `explorer-access`: [Separate listener options from local commands](specs/explorer-access/spec.md).

## Impact

Extend [startup](../../../../crates/zfsui/src/main.rs), tests and the [CLI guide](../../../../docs/CLI.md). No new host operations or runtime dependencies. See [design](design.md) and [tasks](tasks.md).
