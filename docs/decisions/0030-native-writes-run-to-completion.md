# 0030. Let native writes run to completion, one at a time

**Status:** Accepted; [ADR 0043](0043-work-on-existing-files.md) covers long work on files

## Context

A recursive destroy, a rollback over many snapshots or a pool import can take minutes. A timeout with a kill would stop it halfway. Ctrl-C reaches every process in the terminal's foreground group, including a `zfs` child, and systemd stops all processes of a unit by default. A lock in the helper's memory would let a restarted helper start a second write while the first still runs.

## Decision

- **No timeout and no kill.** A native write runs in its own process group. Ending the helper does not end it.
- **Stopping finishes answers.** After a stop the helper accepts nothing new and removes its socket, but running answers have 60 seconds, so that a share change is also checked and, if refused, undone. A job on files ends, except where it holds the write lock, as between the two renames of a swap. This is shorter than the 90 seconds after which systemd kills a service, so a hanging command cannot hold it.
- **No output pipes.** A lost helper must not break the write through a closed pipe. Its output is discarded and only the exit status counts; its [error text](0058-native-error-text.md) goes to a private file.
- **One write per host.** The helper takes an exclusive `flock` on the root-owned `/run/zino/write.lock`, and the native command inherits the descriptor. The kernel holds the lock until the last holder exits, so a restarted helper, or one for another account, refuses writes as busy.
- **Refuse, never queue.** A write that arrives during another is refused at once, so no stale plan runs later.
- **Reads stay concurrent and bounded.** Scope, comparisons and previews are answered during a write, with ten seconds per native reading and about 30 for a comparison. A timeout is reported as one, not as a failed reading.
- **Unknown stays unknown.** `serve` waits up to 120 seconds for a write, then says that the outcome is unknown and asks the operator to check.
- The 0.5 unit uses `KillMode=process`.

## Alternatives

- A longer timeout with a kill interrupts a legitimate operation, only later.
- Queueing would run a plan after its state may have changed.
- Showing every write as a native task is worth doing for long pool operations; resilver and expansion already report progress.
- Ignoring SIGINT in the child covers neither systemd nor a closed terminal.
- Recording a process ID needs protection against reuse and cleanup after a crash.

## Consequences

A hung command, for example on a suspended pool, blocks further writes until it ends or the operator intervenes, also after a restart of the helper. The message must say that a native write still runs. Reading stays available. The guest scenario `e2e-interruption` covers Ctrl-C, a closed terminal and a killed helper during a slow write, each followed by a restart and a second write. A host test sends SIGINT, SIGTERM, SIGHUP and SIGKILL to the whole process group. Pool management adds task observation for operations that outlast the Apply request.
