# 0006. Delegate scheduling to systemd

**Status:** Proposed

## Context

Recurring maintenance must keep running when the web service is stopped or removed. Observing work, including scrubs started over SSH, is decided separately in [ADR 0016](0016-observe-native-work.md).

## Decision

Let OpenZFS own native operations. Prefer existing timers and native tools for recurring maintenance and transient systemd services for long managed processes. Use `zbus` for systemd D-Bus operations. Detect existing schedules, including Debian's `/etc/cron.d/zfsutils-linux`, before adding a timer, so the same pool is not scrubbed twice.

## Alternatives

An in-process scheduler couples storage to web service uptime. A persistent job database still cannot discover external work alone. Rotated JSONL is a possible fallback if journal retention proves insufficient.

## Consequences

Before adoption, prove that essential timers still work after uninstall. Stopping a `zfs-scrub@` unit pauses its scrub, so zfsui must not stop a unit to cancel work.
