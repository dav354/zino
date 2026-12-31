# task-observation Specification

## Purpose

How the explorer identifies scrubs, resilvers, RAIDZ expansions and TRIM from native state and reads their journal history without escalating privileges.

## Requirements

### Requirement: Recognize native work from host state

The explorer SHALL derive scrub, resilver and TRIM tasks from unprivileged native status with kind, pool, state, origin, start time and exact progress. It SHALL name no actor rather than infer one.

#### Scenario: Scrub started over SSH

- **WHEN** an administrator starts a scrub over SSH while `serve` runs
- **THEN** a running scrub task for that pool appears with origin external, no actor and progress matching native status in bytes

#### Scenario: Paused and resumed scrub

- **WHEN** the scrub is paused and later resumed
- **THEN** the same task shows paused and then running again, without a second task

#### Scenario: Scrub started by a timer unit

- **WHEN** `zfs-scrub@tank.service` starts a scrub, is stopped and started again
- **THEN** the task names the unit as its origin while the unit is active and remains one task with the same ID across both invocations

#### Scenario: Unit ended before the server looked

- **WHEN** `serve` first sees a scrub that began while the journal shows `zfs-scrub@tank.service` as just started
- **THEN** the task names the unit, and without access to the journal its origin stays external

#### Scenario: TRIM across several devices

- **WHEN** a TRIM runs on every leaf vdev of a pool and is then suspended
- **THEN** one TRIM task for the pool sums the devices' progress and shows paused

#### Scenario: Resilver after a replacement

- **WHEN** a mirror member is replaced
- **THEN** a resilver task appears with progress and completes when native status reports it finished

#### Scenario: Sequential rebuild

- **WHEN** a sequential rebuild runs, with or without an earlier scan
- **THEN** a resilver task shows it as running with unknown progress and start time

### Requirement: Stable identity across restarts

Task IDs SHALL depend only on native state, so a restarted `serve` recovers running and last completed work without duplicates.

#### Scenario: Restart during a scrub

- **WHEN** `serve` stops with SIGTERM during a scrub and starts again
- **THEN** the scrub continues uninterrupted and the restarted process reports it with the same ID

#### Scenario: Work disappears

- **WHEN** a pool with a running task is exported or status can no longer be read
- **THEN** the task becomes stale or unknown and is never reported as completed

### Requirement: History with explicit access

The explorer SHALL read task history from journald with fixed arguments and bounded output and SHALL report denied journal access as such.

#### Scenario: Journal denied

- **WHEN** the account running `serve` is not allowed to read the system journal
- **THEN** history reports denied with a sanitized reason, and live tasks remain available

#### Scenario: Journal readable

- **WHEN** the account may read the system journal
- **THEN** history lists ZED events and ZFS unit messages for scrubs and TRIM with their time and no invented actor

### Requirement: Observation without escalation

Task observation MUST NOT start, pause, stop or cancel native work or units, and MUST NOT retry a denied read through root, `sudo` or a helper.

#### Scenario: Denied native events

- **WHEN** a read such as `zpool events` or `zpool history` is denied
- **THEN** Zino does not run it with other privileges and the guest shows no command changed storage or unit state

### Requirement: RAIDZ expansion as a task

The explorer SHALL show a RAIDZ expansion reported by native status as a task of its own, next to a scrub or resilver of the same pool, and SHALL offer no control for it.

#### Scenario: Running expansion

- **WHEN** a disk was attached to a RAIDZ VDEV and the expansion runs
- **THEN** the panel, the API and `zino tasks` show it with the bytes moved and to move

#### Scenario: Finished expansion

- **WHEN** native status reports the expansion as finished with fewer bytes moved than first estimated
- **THEN** the task is completed and shows no missing remainder

#### Scenario: Waiting for a resilver

- **WHEN** native status says that the expansion waits for a resilver
- **THEN** the task is paused

### Requirement: Results of Zino operations

The task panel SHALL list operations applied through Zino with time, account, target and outcome, separate from observed native work and without secrets.

#### Scenario: Snapshot created in the browser

- **WHEN** an operator applies a snapshot plan
- **THEN** the panel shows the operation with origin Zino, the account, the target and its verified result on every open page

#### Scenario: Unknown outcome

- **WHEN** the helper does not answer a write in time or cannot read the result back
- **THEN** the panel shows the outcome as unknown, not as failed or completed

#### Scenario: Connection lost during Apply

- **WHEN** the browser goes away while an Apply with several commands runs
- **THEN** the remaining commands still run in order, and the panel shows the result

#### Scenario: Restart

- **WHEN** `serve` restarts
- **THEN** earlier results are gone and native work is rediscovered
