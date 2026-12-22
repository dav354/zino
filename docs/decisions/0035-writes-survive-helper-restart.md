# 0035. Keep native writes running and locked across a helper restart

**Status:** Accepted, guest verification pending; amends [ADR 0030](0030-native-writes-run-to-completion.md)

## Context

ADR 0030 promises that stopping the helper does not kill a running write and that only one write runs at a time. Neither holds yet. Ctrl-C reaches every process in the terminal's foreground process group, including the `zfs` child. systemd stops all processes of a unit by default. The write lock lives in the helper's memory, so a restarted helper accepts a second write while the first still runs.

## Decision

- Start every native write in its own process group.
- Hold an exclusive `flock` on a root-owned lock file below `/run/zfsui` and let the child inherit the open descriptor. The kernel keeps the lock until the last holder exits, so a restarted helper, or a second helper for another account, refuses writes as busy.
- Losing the helper must not end the write through a closed output pipe. A write therefore has no pipes: its output goes to `/dev/null` and only its exit status counts. The helper never showed or logged that output.
- The 0.5 unit uses `KillMode=process`.

## Alternatives

- Ignoring SIGINT in the child does not cover systemd or a closed terminal.
- Recording a process ID needs protection against reuse and cleanup after a crash.

## Consequences

A hung command keeps the lock after a restart; the message must say that a native write still runs. Test Ctrl-C, SIGTERM, a closed terminal and a killed helper in the Debian guest during a slow write, each followed by a restart and a second write.
