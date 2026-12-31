# Schedule maintenance

**Status: approved on 2026-12-25.** Follows [Install Zino](../install-zino/proposal.md) and the module parameters in 0.5. It builds on ADRs [0006](../../../docs/decisions/0006-systemd-task-management.md) and [0032](../../../docs/decisions/0032-snapshot-retention-with-sanoid.md).

## Why

Zino can start a scrub but not say when the next one runs, or whether any runs at all. On Debian a cron job scrubs every pool without showing it anywhere. Snapshots are taken only by hand, and no disk tests itself unless someone set up `smartd`.

## What Changes

- **Scrub and TRIM** per pool: off or at any time that systemd understands, with the timers that OpenZFS installs.
- **Moving a pool from Debian's cron job** to such a timer, in one reviewed change.
- **Snapshots** per dataset, optionally with everything below it: how many hourly, daily, weekly, monthly and yearly ones to keep. sanoid takes and deletes them.
- **SMART self-tests** for the disks of a pool, short and long as two schedules: weekly and monthly, or at any other time.
- **One list** of all schedules, also those that Zino did not set up, with last run, next run and result.

Everything runs without Zino and stays after its removal. Zino never edits a file it did not write.

Not in this change: free times for snapshots, snapshot scripts, replication, error reports by mail, editing `/etc/sanoid/sanoid.conf`, `smartd.conf` or cron files, and the other host controls of 0.5.

## Capabilities

### New Capabilities

- `maintenance-schedules`: [Schedules, their origin, results and removal](specs/maintenance-schedules/spec.md).

### Modified Capabilities

- `write-helper`: [A grant for schedules](specs/write-helper/spec.md).

## Impact

A new helper operation for each kind of schedule, native readings, a tab on datasets, a section on the pool page and one entry in the tree. sanoid and `smartmontools` stay optional. No new Rust dependency. See the [design](design.md) and [tasks](tasks.md).
