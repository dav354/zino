# Rework the pages

**Status: approved.**

## Why

The dashboard and the pool page hold what an operator needs, but spread it over plain lists, repeat sizes and leave out the first question about a pool: how many disks may still fail. Temperatures sit one page deeper, and the load of a pool cannot be seen at all.

## What Changes

- Every page starts with one row: title, state, actions and the time of the reading. Its sections have flat header lines.
- Times are short and local with scripts, and exact in UTC without them.
- The dashboard shows the redundancy, disks, temperature and last scrub of each pool, and four charts side by side.
- The pool page puts what needs attention first, then facts, load and one table of devices.
- Shares are grouped by protocol, snapshots show the space only they use, and the page of a disk gets readable charts.

The maintainer decided on 2026-12-24, after seeing drafts of both pages:

1. The pool page has a live chart. Until now only the dashboard read live values.
2. "Largest datasets" on the dashboard and the datasets on the pool page go. The tree shows them.
3. Large disk symbols remain only for pools with many disks. Smaller pools get a small one in each row.
4. The dashboard and the pool page show temperatures.
5. The charts no longer show an average over the range.

Not in this change: replacing a disk, a history of temperatures that Zino records, throughput as ZFS counts it.

## Capabilities

### Modified Capabilities

- `explorer-ui`: [page layout, times, redundancy, pool page](specs/explorer-ui/spec.md).
- `live-metrics`: [charts of a pool and a disk](specs/live-metrics/spec.md).
- `disk-health`: [temperatures](specs/disk-health/spec.md).

## Impact

No new dependency, helper request or privilege. One new read route for temperatures. See the [design](design.md) and the [tasks](tasks.md).
