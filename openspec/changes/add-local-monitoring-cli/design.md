# Local monitoring commands

## Context

Startup currently constructs an Axum router for every valid invocation. A local command needs neither a router nor an HTTP session.

## Goals / Non-Goals

Match the existing read models under the caller's permissions. Do not query unrelated dataset properties or present the journal as a durable task database.

## Decisions

- Parse the entire command before selecting a runner. Keep port options on listener modes. Reject root before native queries. Use the existing fixed version and pool probes for `status` and the task sampler for both task commands. Keep presentation separate from HTML.
- Print human-readable records to stdout with explicit units, UTC times, stable task IDs and unknown values. Escape terminal controls in native strings. Send sanitized diagnostics to stderr. Propose exit 2 for usage, 1 for required read or startup failure and 0 for successful reads, including empty results. A degraded pool is a successful observation. Journal data is optional.
- Follow starts with a snapshot, then uses the existing busy/idle cadence and state transitions. Print changed tasks and removals, report stale readings and recovery, and never infer completion. Read a bounded journal snapshot separately at startup and on lifecycle transitions, not every progress tick. Label snapshots as recent context, not a lossless log tail. Stop journal reads after denial. Handle interruption using the existing signal path.

## Risks / Trade-offs

Independent followers cost one sampling loop each. Journal snapshots can overlap or miss late events. Review that limitation and exit semantics before implementation. Native JSON, raw stderr and arbitrary journal messages do not belong in terminal output.
