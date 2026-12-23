# Show the health of one disk

**Status: implemented for [0.4](../../../../ROADMAP.md#04--interface-and-native-file-sharing), merged and archived.** See the [evidence](evidence.md). Follows the [rebuilt interface](../2026-12-23-rebuild-interface/proposal.md).

## Why

The pool page says that a disk has errors, but not whether the disk itself is failing, how old or worn it is, or which serial number to look for in the case.

## What Changes

- A page for each disk of a pool with a plain verdict, SMART values, self-test results, ZFS errors and activity.
- A read-only helper request for the SMART data of one pool member ([ADR 0041](../../../../docs/decisions/0041-smart-through-the-helper.md)).
- Not in this change: starting self-tests, a history of the values, alerts, disks outside of pools, and power-loss protection as a plain fact.

## Capabilities

### New Capabilities

- `disk-health`: [SMART data of pool members](specs/disk-health/spec.md).

## Impact

`smartctl` is optional: without it the page names the package `smartmontools`. See the [tasks](tasks.md).
