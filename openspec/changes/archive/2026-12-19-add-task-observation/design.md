# Task observation design

## Context

0.1 reads inventory on every request and keeps the last good reading per section. There is no background work, no JavaScript and no event stream. [ADR 0016](../../../../docs/decisions/0016-observe-native-work.md) sets the sources and identity rules. The [lab fixture](../../../../tests/fixtures/debian-13/openzfs-2.3.9/tasks.json) contains every state used below.

## Goals / Non-Goals

Recover one running task after a `serve` restart without interrupting or duplicating it, and share one reading among all clients. Do not control work, change schedules or collect performance metrics yet.

## Decisions

1. **Derive tasks from `zpool status -jpt`.** Map `scan_stats` to a scrub or resilver: `SCANNING` with `scrub_pause` `0` is running, a non-zero `scrub_pause` is paused, `FINISHED` is completed and `CANCELED` is cancelled. The ID combines the scan kind, pool GUID and `start_time`. Map leaf `trim_state` to one TRIM task per pool: `ACTIVE`, `SUSPENDED`, `COMPLETE` and `CANCELED`; `UNTRIMMED` means no task. Progress uses exact bytes: `issued` of `to_examine` for scans, the sum of `trimmed` of `to_trim` for TRIM. Report scan `errors` with a completed task; status has no failed state. Derive rate and ETA from two samples of the same task; before that they are unknown.
2. **Mark vanished work as unknown.** If a task's pool disappears or status fails, keep the last task state, mark it stale and change a running task to unknown after the next successful reading without it. Never turn it into completed.
3. **Attribute origin from units only.** `systemctl list-units --output=json` for `zfs-scrub@*` and `zfs-trim@*`. An active unit whose instance is the pool name marks the task as started by that unit. Everything else is `external`. The actor is always unknown in this change.
4. **One sampler per process.** Run status sampling only while at least one event subscriber is connected: every 2 seconds while a task is running or paused, every 10 seconds otherwise. Inventory requests share an in-flight reading and reuse one younger than 2 seconds. Refresh still reaches the host after that age. The demo has no sampler.
5. **Stream with epochs.** Each process start draws a random epoch. Events carry `id: <epoch>-<seq>`. A new subscriber, or one whose `Last-Event-ID` has a foreign epoch or a sequence older than the last 64 events, first receives a `snapshot` event with all tasks, the last successful observation time and any status error. History access is checked on demand. Otherwise missed `task` events are replayed. Clients replace tasks by ID, so a replay never adds rows. A subscriber that falls behind the bounded queue gets a fresh snapshot; others are unaffected. Send a comment every 15 seconds to keep proxies open.
6. **Keep visible panels signed in.** The stream requires a valid session and ends at logout or expiry. Per [ADR 0018](../../../../docs/decisions/0018-visible-panel-activity.md) a visible panel sends a keepalive every 5 minutes; the open stream itself is not activity. The timeouts of [ADR 0013](../../../../docs/decisions/0013-foreground-login.md) are unchanged. After a restart every client signs in again, because sessions live in memory.
7. **History from the journal.** `journalctl -o json -n 200 --output-fields=…` with `-t zed` and `-u zfs-scrub@*.service -u zfs-trim@*.service`, bounded like other probes. Keep only known maintenance classes, `eid` and pool name from root ZED records. Use PID 1's message IDs to describe unit transitions. Never relay arbitrary journal text. Exit 1 with the permission hint becomes `denied`. Read history on request, not in the sampler.
8. **Panel without a framework.** Askama renders the panel on every page from the current snapshot. A small embedded `tasks.js` opens `EventSource` and updates rows. The CSP gains `script-src 'self'` and `connect-src 'self'` only. Without JavaScript the panel is correct as of page load.
9. **Build streams with `futures-util`.** [ADR 0017](../../../../docs/decisions/0017-stream-dependency.md) adds it as a direct dependency; it was already in `Cargo.lock`.

## Risks / Trade-offs

- TRIM identity by pool cannot tell one long TRIM from a completed and a new one while zfsui was down.
- A scan cancelled and restarted in the same second would keep its ID.
- Pausing changes neither `state` nor `start_time`; only `scrub_pause` shows it, so parser tests must cover it explicitly.
- Polling every 2 seconds costs one `zpool status` per interval while someone watches. ZED journal follow as a sampling hint can come later.

## Validation and rollback

Parser tests use the stages from `tasks.json`. Router tests use a fake runner and fake clock for the sampler, stream, resync, lag and session expiry. The guest exit test uses throttled disks like the lab scenario. Stop `serve` to remove everything; no host state changes.
