# Observe scrubs, TRIM and resilvers live

**Status: implemented, reviewed and archived.** See the [baseline specs](../../../specs/) and [scenario evidence](evidence.md).

## Why

An administrator who starts a scrub over SSH should see it in zfsui, close the browser, restart `serve` and find the same scrub again. This is the [0.2 exit criterion](../../../../ROADMAP.md#02--watch-work-happen) and the [vision promise](../../../../VISION.md#promises-worth-testing) that SSH and the UI are peers. The [task observation lab](../../../../tests/vm/README.md#task-observation-for-02) showed which reads an unprivileged account can do. [ADR 0016](../../../../docs/decisions/0016-observe-native-work.md) defines how to use them.

## What Changes

- One sampler per `serve` process reads `zpool status -jpt` and derives scrub, resilver and TRIM tasks with stable IDs, origin, progress and state. Page loads share recent inventory readings instead of running six queries each.
- `GET /api/v1/tasks` returns the current tasks. `GET /api/v1/events` streams changes over SSE and resynchronizes from a fresh snapshot after a gap or restart.
- `GET /api/v1/history` reads ZED and ZFS unit messages from journald, or reports that the journal is denied.
- A task panel at the bottom of every page shows the snapshot without JavaScript and updates live with a small embedded script. The demo shows a synthetic running scrub.
- The Debian guest runs the exit test: a scrub started by the harness, two browser clients, a browser close, `serve` restarted with SIGTERM and both clients reconnecting to one uninterrupted task. The same run traces `serve` for outgoing connections, a gap left by 0.1.

Out of scope: starting, pausing or cancelling work, schedule changes, live ARC, CPU, pressure, network and disk metrics, CLI `status` and `tasks`, OIDC, the Homepage summary, themes and CI. See the [roadmap](../../../../ROADMAP.md#02--watch-work-happen).

## Capabilities

### New Capabilities

- `task-observation`: [Recognize native work and its history without privileges](specs/task-observation/spec.md).
- `live-updates`: [Share samples and stream changes to reconnecting clients](specs/live-updates/spec.md).

### Modified Capabilities

- `explorer-ui`: [Add the task panel](specs/explorer-ui/spec.md).
- `explorer-access`: [Authorize the event stream and keep the demo stream synthetic](specs/explorer-access/spec.md).

## Impact

New read-only queries for `zpool status -jpt`, `systemctl` and `journalctl`, a background task in `serve`, new routes, an embedded script and a wider CSP. `futures-util` becomes a direct dependency without adding crates to `Cargo.lock` ([ADR 0017](../../../../docs/decisions/0017-stream-dependency.md)). A visible panel keeps its session alive ([ADR 0018](../../../../docs/decisions/0018-visible-panel-activity.md)). Partial failure of a single query and a real version mismatch remain covered by fixtures only. See [design](design.md) and [tasks](tasks.md).
