# 0037. Keep metric history in fixed ring buffers

**Status:** Accepted

Supersedes the on-demand sampling and the missing history of [ADR 0020](0020-dashboard-metrics-stream.md). Its separate stream stays.

## Context

The dashboard shows only the current load, so the operator cannot see what happened before opening it. Proxmox VE answers this with averages and maxima per hour, day, week and month.

## Decision

Sample for as long as `serve` runs and keep each range in a ring buffer of fixed length. Every slot holds the average and the peak of its interval, or nothing if no reading succeeded. Keep the buffers in memory. A foreground run writes no files.

Once 0.5 installs a service with a state directory, save the buffers to one file there and load them at start.

## Alternatives

- SQLite handles unknown queries and long retention, but these series are fixed and small. It would add a dependency, migrations and a file format to support.
- RRDtool does the same job as an external program with its own files.
- Prometheus or VictoriaMetrics suit several hosts. Exporting to them stays a later option.

## Consequences

`serve` reads a few files in `/proc` every two seconds even without an open dashboard. Measure that idle cost. A new device or interface gets its series when it appears; limit how many are kept. Until 0.5 a restart loses the history.
