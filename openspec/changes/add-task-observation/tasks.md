## 1. Review

- [x] 1.1 Capture unprivileged status, events, history, journal and timer evidence in the [Debian guest](../../../tests/vm/README.md#task-observation-for-02).
- [x] 1.2 Decide the stream dependency ([ADR 0017](../../../docs/decisions/0017-stream-dependency.md)) and session activity ([ADR 0018](../../../docs/decisions/0018-visible-panel-activity.md)).
- [ ] 1.3 Review this change, [ADR 0016](../../../docs/decisions/0016-observe-native-work.md) and the narrowed [ADR 0006](../../../docs/decisions/0006-systemd-task-management.md).

## 2. Native readers

- [ ] 2.1 Parse tasks from `zpool status -jpt` with fixture tests for every stage in `tasks.json`: running, paused, cancelled and finished scrubs, the resumed timer scrub, TRIM states and resilver. Cover malformed and missing fields.
- [ ] 2.2 Read ZFS units with fixed `systemctl` arguments and attribute origin. Test an active unit, an inactive unit and a unit for another pool.
- [ ] 2.3 Read history with fixed `journalctl` arguments and bounded output. Test denied access, ZED lines out of `eid` order and unit messages.

## 3. Sampling and stream

- [ ] 3.1 Add the per-process sampler and shared inventory reading. With a fake runner and clock, test interval changes, no sampling without subscribers and one reading for concurrent requests.
- [ ] 3.2 Add `GET /api/v1/tasks`, `GET /api/v1/history` and `GET /api/v1/events`. Test snapshot, replay, foreign epoch, lag, heartbeat, logout and expiry, the keepalive route, and unknown tasks after vanished work.
- [ ] 3.3 Give the demo synthetic tasks and a stream without a sampler. Extend the demo isolation tests.

## 4. Interface

- [ ] 4.1 Render the task panel on every page, add the embedded script and widen the CSP. Test escaping, the no-script view, unknown values and that a hidden page sends no keepalive.
- [ ] 4.2 Extend the [local demo test](../../../tests/e2e/demo.spec.js) with the synthetic task panel.

## 5. Guest acceptance

- [ ] 5.1 Extend the e2e guest with throttled disks and harness steps that start a scrub over SSH, pause and resume it, run `zfs-scrub@tank.service`, restart `serve` with SIGTERM, add `alice` to `systemd-journal` and export the pool.
- [ ] 5.2 In Playwright, follow the scrub in two browser contexts, close one, restart `serve`, sign in again in both and check one task per client with the same ID and progress not lower than before. Check that the guest saw no cancelled or restarted scrub and that history changes from denied to readable.
- [ ] 5.3 Trace `serve` with `strace` in the guest and check for outgoing connections other than the loopback listener.

## 6. Evidence and docs

- [ ] 6.1 Record scenario evidence in `evidence.md` and check the applicable [promises](../../../VISION.md#promises-worth-testing).
- [ ] 6.2 Update the README preview, CLI and integration docs for the shipped routes, and the journal group note for operators.
- [ ] 6.3 After review and merge, accept ADR 0016, archive the change and reconcile the baseline specs.
