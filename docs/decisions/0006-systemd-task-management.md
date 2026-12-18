# 0006. Observe native work and delegate scheduling to systemd

**Status:** Proposed

## Context

A scrub started over SSH should be as visible as one started from the UI. Closing a tab or restarting the web service must not cancel maintenance.

## Decision

Let OpenZFS own native operations. Prefer existing timers and native tools for recurring maintenance and transient systemd services for long managed processes. Use `zbus` for systemd D-Bus integration. Reconcile live ZFS status and service state with ZED and journal events. Stream authorized changes over SSE. Treat the journal as history, not a durable queue.

## Alternatives

An in-process scheduler couples storage to web service uptime. A persistent job database still cannot discover external work alone. Rotated JSONL is a possible fallback if journal retention proves insufficient.

## Consequences

Task history depends on retention. Origin, actor or outcome can be unknown. Before adoption, demonstrate a scrub started via SSH, reconnect and restart without duplicates, then prove essential timers still work after uninstall.
