# maintenance-controls Specification

## Purpose

How operators review and apply scrub and TRIM commands in the explorer, and when a plan can no longer be used.

## Requirements

### Requirement: Scrub and TRIM through a reviewed plan

The explorer SHALL offer start, pause, resume and stop for scrubs and start, suspend, resume and cancel for TRIM only when native state allows them, show a plan with the native command before applying it, and apply each plan at most once.

#### Scenario: Start a scrub

- **WHEN** a signed-in operator opens the pool page of an idle pool, chooses **Start scrub**, reviews the preview and applies it
- **THEN** the preview names `zpool scrub` and the pool, the scrub starts natively, and the task panel shows one running scrub with origin external

#### Scenario: Pause, resume and stop

- **WHEN** the operator pauses, resumes and then stops a running scrub and does the same for a TRIM
- **THEN** each step changes the native state as previewed and the task keeps its identity until the work is stopped or cancelled

#### Scenario: Stale plan

- **WHEN** the state changes over SSH between preview and apply, or the plan is older than two minutes
- **THEN** applying is refused, nothing runs and the operator gets a new preview of the current state

#### Scenario: Applied twice

- **WHEN** the operator submits the same plan twice or from two tabs
- **THEN** exactly one command runs and the second submission is refused as used

#### Scenario: Native failure

- **WHEN** the command fails or the pool disappears before it runs
- **THEN** the result shows a sanitized failure and the observed state and never reports success

### Requirement: No controls without write access

The explorer SHALL show maintenance controls only in `serve` without `--read-only`. The demo SHALL show none.

#### Scenario: Read-only and demo

- **WHEN** `serve --read-only` or the demo renders a pool page, or a client posts directly to a write route there
- **THEN** no control is shown and the request is refused without contacting a helper

### Requirement: Scrub of damaged files

The explorer SHALL offer a scrub of only the blocks with known errors when a pool lists data errors and no scrub or resilver runs or is paused, through the same reviewed plan as other maintenance.

#### Scenario: Pool with data errors

- **WHEN** an operator opens the page of a pool that lists data errors, chooses **Scrub damaged files**, reviews and applies it
- **THEN** the page names the data errors, the preview names `zpool scrub -e` and says where its progress appears, and the native error scrub runs

#### Scenario: Nothing to check

- **WHEN** the pool lists no data errors, or another scan runs or is paused
- **THEN** the page does not offer it, and a direct request is refused without running anything
