# Complete the views

**Status: approved on 2026-12-30.** It collects what is left of the interface for 0.5 and needs no decision of its own.

## Why

The reviews before 0.5 and the plan for it left small gaps in what the pages show and how forms behave.

## What Changes

- **Tree**: a filter.
- **Pool**: fragmentation, compression ratio and average latency for each disk. A faulted disk is named by the path and GUID that ZFS recorded.
- **Disk**: start a self-test now. ECC memory and power-loss protection as plain facts, or “not reported”.
- **Tasks**: details on double click and with a button. The devices of the charts sort by load.
- **Forms**: an expired session keeps page and user name, and Escape asks before it drops entries. Parameters discard like shares.
- **Mount and Unmount** on a dataset.
- **Missing packages** once in the settings.
- **Tuning** explained at the setting it concerns, with the measurement behind it.
- **Names**: each step and each destructive button names its act the same way everywhere.
- **Layout for each person**: width of the tree and height of the task panel, in their file.

Not in this change: replacing a disk, histograms of latency and any button that tunes by itself.

## Capabilities

### Modified Capabilities

- `explorer-ui`: [Tree, tasks, forms and explanations](specs/explorer-ui/spec.md).
- `disk-health`: [Facts and self-tests of a disk](specs/disk-health/spec.md).
- `dataset-lifecycle`: [Mount and unmount](specs/dataset-lifecycle/spec.md).

## Impact

The helper starts and stops a self-test under the rule for schedules, and mounts under the grant for datasets. The layout needs [Configure Zino with files](../configure-with-files/proposal.md). See the [tasks](tasks.md).
