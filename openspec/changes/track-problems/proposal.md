# Track problems across restarts

**Status: approved on 2026-12-30.** It builds on [ADR 0061](../../../docs/decisions/0061-remember-what-was-here.md) and the list from [Improve daily use](../improve-daily-use/proposal.md).

## Why

If a pool is missing after a restart, the dashboard shows the others as healthy and says nothing. For a share of Zino on that pool it even says "Remove the share", which is wrong advice while the pool is only not imported. A dead disk loses its serial number on the page at the moment it matters. And a warning that the operator knows about cannot be put aside, so the list loses its worth.

## What Changes

- **Missing pool:** a line under **Needs attention** with the name and when it was last seen. **Not always here** ends the warning for a pool such as a USB backup, **Forget** removes the pool.
- **Share without a dataset:** the advice names the missing pool first, and removal only for a dataset that is gone for good.
- **Last known disk:** model, serial number and size of a member that no longer answers, marked as remembered.
- **Mute:** one line of the list for 1, 7, 30 or 90 days with an optional reason. Muted lines stay reachable below the list.

Not in this change: a bay for each disk, which comes with [pool management](../add-pool-management/proposal.md), a history of replaced disks, purchase dates, and notifications.

## Capabilities

### New Capabilities

- `known-pools`: [Missing pools and muted warnings](specs/known-pools/spec.md).

### Modified Capabilities

- `network-shares`: [Advice for a share without a dataset](specs/network-shares/spec.md).
- `disk-health`: [Identity of a disk that is gone](specs/disk-health/spec.md).

## Impact

One private file of `serve`. No helper operation, grant or dependency. See the [tasks](tasks.md).
