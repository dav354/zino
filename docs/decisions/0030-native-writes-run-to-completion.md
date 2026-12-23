# 0030. Let native writes run to completion, one at a time

**Status:** Accepted; process group and lock are amended by [ADR 0035](0035-writes-survive-helper-restart.md), long work on files by [ADR 0043](0043-work-on-existing-files.md)

## Context

The helper ran every native command with the 10-second read timeout and killed it on expiry. A recursive destroy, a rollback over many snapshots or a slow `zfs create` could then stop halfway, and the operator saw "zfs reported a failure" for a command the helper had interrupted. The helper also answered one connection at a time, so a long restore made every dataset page wait for its scope check. Pool management will add `zpool import`, `export` and `create`, which can legitimately take minutes.

## Decision

- **Writes run to completion.** The helper never kills a native write, imposes no timeout on it and keeps draining its output beyond the size limit. Stopping the helper does not kill a running write either; its result is then unknown to Zino.
- **One write at a time.** A write that arrives while another runs is refused at once as busy instead of queueing behind it, so no stale plan runs later.
- **Reads stay concurrent and bounded.** Scope, `hello`, comparisons and restore previews are answered while a write runs, with the existing 10-second timeout per native read. A timed-out read is reported as such, not as a failed reading.
- **Unknown outcomes stay unknown.** `serve` waits up to 120 seconds for a write's answer, then reports that the outcome is unknown and asks the operator to check the state. A retry during the write is refused as busy.

## Alternatives

- A longer timeout with a kill still interrupts a legitimate operation, only later.
- Queueing writes would run a plan after its state may have changed.
- Showing every write as a task is worth doing for long pool operations; zpool already exposes resilver and expansion progress, which the task panel observes.

## Consequences

A hung native command, for example on a suspended pool, blocks further writes until it ends or the operator intervenes; reads and the explanation stay available. The helper needs a per-connection task and a write lock. Pool management adds task observation for operations that run longer than the Apply request.
