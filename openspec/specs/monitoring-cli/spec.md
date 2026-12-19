# monitoring-cli Specification

## Purpose

How `status`, `tasks` and `tasks follow` read pools and native work in a terminal as the calling user, without the web server.

## Requirements

### Requirement: Local read-only inspection

Monitoring commands SHALL use the invoking non-root account, fixed read-only queries and sanitized terminal output without an HTTP service, PAM prompt or escalation.

#### Scenario: Status over SSH

- **WHEN** a caller runs `status` with `serve` stopped and a degraded mirror imported
- **THEN** the tool and module versions, pool name, degraded health, size, allocated and free space agree with native readings and the command exits successfully

#### Scenario: No pools versus unreadable pools

- **WHEN** the pool listing is confirmed empty or the required read is denied
- **THEN** the first case reports no imported pools and exits 0, while the second reports a sanitized error on stderr and exits 1 without claiming an empty host

#### Scenario: Invalid privilege or unsafe text

- **WHEN** root invokes a monitoring command or an unprivileged reading contains terminal escape sequences
- **THEN** root is refused before querying and the unprivileged output cannot execute terminal controls or expose raw diagnostics

### Requirement: Observe tasks in a terminal

The CLI SHALL show native tasks using the same identity, state, origin and progress as the explorer and distinguish optional journal context from live observations.

#### Scenario: Tasks without journal access

- **WHEN** `tasks` observes a scrub but the journal is denied
- **THEN** it prints the scrub ID, pool, origin, unknown actor, state and byte progress, reports the journal limitation separately and exits 0

#### Scenario: Readable maintenance history

- **WHEN** `tasks` or `tasks follow` starts with readable ZED and unit entries
- **THEN** the output distinguishes recent sanitized journal entries from live tasks and never treats a history entry as another running task

#### Scenario: Follow through failure and recovery

- **WHEN** a followed scrub pauses, status fails and the next valid sample shows the scrub running again
- **THEN** output identifies the same task, flags stale progress during failure and reports recovery without inventing completion

#### Scenario: Interrupt the observer

- **WHEN** a caller interrupts `tasks follow` during a scrub
- **THEN** sampling ends, no native control operation runs and the same scrub continues
