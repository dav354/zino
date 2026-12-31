# 0037. Stream metrics apart from tasks and keep their history in memory

**Status:** Accepted

## Context

The [task stream](../../openspec/specs/live-updates/spec.md) keeps 64 changes for reconnecting clients; frequent samples would push task events out. Current load alone does not show what happened before the operator opened the dashboard. Proxmox VE answers that with averages and maxima per hour, day, week and month.

## Decision

- Metrics have their own authenticated event stream. Each event is a complete sample without replay, because a slow or reconnecting client needs the latest reading, not every one. All dashboards share one collector.
- Sample every two seconds for as long as `serve` runs. Keep five ranges from an hour to a month in ring buffers of fixed length. A slot holds the average and the peak of its interval, or nothing if no reading succeeded. The number of device series is limited.
- Keep the buffers in memory; a foreground run writes no files. Once 0.5 installs a service with a state directory, save them to one file there every hour and at each stop, and load them at start. Shorter intervals would wake idle disks more often.
- The chart of a pool adds up its disks from these series. A mirror therefore writes twice, and another use of the same disk counts too.

## Alternatives

- One stream for tasks and metrics saves a connection but complicates subscriptions and event IDs.
- Polling per browser duplicates work.
- SQLite handles unknown queries and long retention, but these series are fixed and small. It adds a dependency, migrations and a file format.
- `zpool iostat` counts per pool, but needs a process that runs all the time.
- RRDtool does the same job as an external program with its own files.
- Prometheus or VictoriaMetrics suit several hosts; exporting to them stays a later option.

## Consequences

The dashboard holds a second connection. Browsers open about six per host, so hidden tabs close their streams; more than three visible dashboards in one browser still exceed the limit. The stream is not activity under [ADR 0018](0018-visible-panel-activity.md). `serve` reads a few files in `/proc` even without an open dashboard; that idle cost is not measured yet. A foreground run loses the history at its end, a crash of the service at most the last hour.
