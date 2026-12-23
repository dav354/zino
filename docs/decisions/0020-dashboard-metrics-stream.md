# 0020. Keep live dashboard samples out of task replay

**Status:** Accepted, partly superseded by [ADR 0037](0037-metric-history.md)

## Context

The [task stream](../../openspec/specs/live-updates/spec.md) retains 64 changes for reconnecting clients. Frequent counter samples could evict task events even when no work changes. Only the dashboard needs live performance data.

## Decision

Give dashboard metrics a separate, authenticated server-sent event stream. Share one collector per `serve` process while metrics subscribers exist. Send complete current samples, with no replay log. A slow or reconnecting client needs the latest reading, not every intermediate value. Keep the synthetic demo isolated.

## Alternatives

Multiplexing on the task stream saves a connection but complicates subscriptions and event IDs. Polling per browser duplicates work. A monitoring database would introduce retention and storage policy before either is needed.

## Consequences

The dashboard opens a second connection. Test session expiry, concurrency and disconnections on both streams. Task-only pages must not pay for metric collection. The stream is not activity under [ADR 0018](0018-visible-panel-activity.md). Historical charts and exports remain outside 0.2.
