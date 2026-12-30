# 0006. Delegate scheduling to systemd

**Status:** Accepted; used by [Schedule maintenance](../../openspec/changes/schedule-maintenance/proposal.md)

## Context

Recurring maintenance must keep running when the web service is stopped or removed. Observing work, including scrubs started over SSH, is decided separately in [ADR 0016](0016-observe-native-work.md).

## Decision

Let OpenZFS own native operations. Prefer existing timers and native tools for recurring maintenance. Read and switch units through `systemctl` with fixed arguments, as task observation already does. Detect existing schedules, including Debian's `/etc/cron.d/zfsutils-linux`, before adding a timer, so the same pool is not scrubbed twice.

Schedules are timers, never cron jobs. Units log to the journal, show their last and next run, catch up after downtime and record duration and failure for any collector that reads systemd. For scrub and TRIM use the templates OpenZFS installs, such as `zfs-scrub-monthly@tank.timer`. To move a pool from Debian's cron job, set `org.debian:periodic-scrub=disable` or `org.debian:periodic-trim=disable` on its root dataset in the same reviewed change. The cron file stays as it is and still serves the other pools.

Where no native timer exists, Zino writes units with fixed contents that call the native tool, such as `zino-selftest-long@.timer` with `smartctl`. The only text of a request is the time of a test, in [one owned drop-in](../../openspec/changes/schedule-maintenance/design.md#self-tests) for its timer. The units stay after Zino is removed.

The helper changes schedules only with the option `--schedules`, which needs no dataset, because timers and cron cover whole pools. A request names a pool or a disk, the kind of work and one of off, cron or a time, never a unit or a command. A time is a calendar expression that the helper checks as root with `systemd-analyze`. If no packaged timer has it, the monthly one of the pool gets it through [one owned drop-in](../../openspec/changes/schedule-maintenance/design.md#free-times-for-scrub-and-trim). The helper builds the same plan from its own reading and refuses any difference from the review. It reads the host again after every command, because `systemctl` can answer without an effect.

The new schedule starts before the former one ends, in both directions. If a command fails or the helper dies, the pool has two schedules and never none, and the same choice plans only what is left. Steps are taken back only as long as the former schedule is untouched. After 20 seconds no further command starts, so that a stopped helper ends within its 60 seconds.

## Alternatives

An in-process scheduler couples storage to web service uptime. `zbus` instead of `systemctl` adds a dependency for a handful of calls. A persistent job database still cannot discover external work alone. Rotated JSONL is a possible fallback if journal retention proves insufficient.

## Consequences

Before adoption, prove that essential timers still work after uninstall. Stopping a `zfs-scrub@` unit pauses its scrub, so Zino must not stop a unit to cancel work.
