# Design

## Two looks in the background

The look of the history comes every five minutes and reads all that the dashboard reads. The [memory of pools](../track-problems/proposal.md) looks once an hour with `zpool list` and `zpool status` only, because listing datasets could read from sleeping disks. One loop for both is the goal, but not part of this change. Before it, a guest has to measure whether the readings of the dashboard wake a sleeping disk, by the counters of the kernel as in `e2e-missing`. If they do, the look of the history needs the same limit.
