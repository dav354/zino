# Design

## Redundancy

The core counts from `zpool status` how many disks a group can lose in the worst case:

- A disk counts while it is `ONLINE` and not behind. `DEGRADED` disks have too many errors to rely on.
- A mirror, a `replacing` group and a `spare` group last as long as one of their members.
- RAIDZ and dRAID last until one more member than their parity is gone. The parity comes from the name of the group, such as `raidz2-0`.
- A pool lasts as long as its weakest data, special or dedup group. Log, cache and spare devices do not count.

While a resilver runs, `zpool` names the disks it writes in `scan_processed` and those that wait in `resilver_deferred`. They count as missing until it ends. A sequential rebuild names none, so the answer is then unknown. It is also unknown for any layout that is not listed here. The number may be too low, never too high.

The same count for a group with all its disks intact tells a stripe, which never had redundancy, from a group that lost it. Only the latter is a problem.

## Load of a pool

The chart adds up the disks of the pool from the [existing series](../../../docs/decisions/0037-metric-history.md), so nothing new is sampled. It shows what the disks do: a mirror writes twice, and another use of the same disk counts too. It names no peak, because the peaks of several disks need not fall together.

## Temperatures

`smartctl` through the [helper](../../../docs/decisions/0041-smart-through-the-helper.md) is the only source without a new privilege. The kernel offers temperatures in `/sys` only for NVMe or with the module `drivetemp`, which not every host loads.

- Opening the dashboard or a pool starts a reading in the background for disks without a value from the last 10 minutes, one disk after the other. The page does not wait. Without an open page nothing is read.
- A page with missing values asks `GET /api/v1/temperatures` once. It answers when the reading ends.
- A disk that sleeps, reports nothing or fails is not asked again for 10 minutes either.
- The page of a disk draws the history that SATA disks record themselves and `smartctl -x` returns already. Zino records none, since that would mean polling.

## Alternatives

- **`zpool iostat` for the pool chart** counts per pool, but needs a process that runs all the time.
- **A temperature series in the metric history** would wake up the helper every few minutes on an idle host and can keep a disk from sleeping.
- **Reading temperatures while the page waits** delays it by up to ten seconds for each hanging disk.
