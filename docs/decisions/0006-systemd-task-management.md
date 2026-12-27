# 0006. Delegate scheduling to systemd

**Status:** Accepted; used by [Schedule maintenance](../../openspec/changes/schedule-maintenance/proposal.md)

## Context

Recurring maintenance must keep running when the web service is stopped or removed. Observing work, including scrubs started over SSH, is decided separately in [ADR 0016](0016-observe-native-work.md).

## Decision

Let OpenZFS own native operations. Prefer existing timers and native tools for recurring maintenance. Read and switch units through `systemctl` with fixed arguments, as task observation already does. Detect existing schedules, including Debian's `/etc/cron.d/zfsutils-linux`, before adding a timer, so the same pool is not scrubbed twice.

Schedules are timers, never cron jobs. Units log to the journal, show their last and next run, catch up after downtime and record duration and failure for any collector that reads systemd. For scrub and TRIM use the templates OpenZFS installs, such as `zfs-scrub-monthly@tank.timer`. To move a pool from Debian's cron job, set `org.debian:periodic-scrub=disable` or `org.debian:periodic-trim=disable` on its root dataset in the same reviewed change. The cron file stays as it is and still serves the other pools.

## Alternatives

An in-process scheduler couples storage to web service uptime. `zbus` instead of `systemctl` adds a dependency for a handful of calls. A persistent job database still cannot discover external work alone. Rotated JSONL is a possible fallback if journal retention proves insufficient.

## Consequences

Before adoption, prove that essential timers still work after uninstall. Stopping a `zfs-scrub@` unit pauses its scrub, so Zino must not stop a unit to cancel work.
