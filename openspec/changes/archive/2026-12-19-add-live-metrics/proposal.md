# Watch host load alongside native work

**Status: implemented for [0.2](../../../../ROADMAP.md#02--watch-work-happen), reviewed and archived.** See the [scenario evidence](evidence.md).

## Why

Scrub progress alone cannot tell an operator whether the host is short of memory or busy moving data. Show current load on the dashboard without requiring a monitoring service.

## What Changes

- Show ARC size and target, CPU utilization, CPU/memory/I/O pressure and per-interface and per-device throughput. Keep collection failures local to the affected source.
- Share a [dedicated metrics stream](../../../../docs/decisions/0020-dashboard-metrics-stream.md) among dashboard viewers. Demonstrate the same display with synthetic data.
- Exclude retention, export, tracing, SMART, latency analysis, write controls and the Homepage summary.

## Capabilities

### New Capabilities

- `live-metrics`: [Bounded sampling, units, access and latest-value delivery](specs/live-metrics/spec.md).

### Modified Capabilities

- `explorer-ui`: [Dashboard readings and freshness](specs/explorer-ui/spec.md).

## Impact

New unprivileged Linux reads, one proposed SSE route and a dashboard enhancement. Verify the sources in a guest before finalizing the wire format. See [design](design.md) and [tasks](tasks.md).
