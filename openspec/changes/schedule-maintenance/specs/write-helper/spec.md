## ADDED Requirements

### Requirement: Grant for schedules

The helper SHALL change schedules only with `--schedules`, and a snapshot policy only for a dataset that a `--datasets` grant covers too.

#### Scenario: Without the grant

- **WHEN** a helper without `--schedules` is asked to change a schedule
- **THEN** it refuses, names the missing option and runs nothing

#### Scenario: Dataset outside the grant

- **WHEN** a helper with `--schedules --datasets tank/media` is asked for a policy on `tank/other`
- **THEN** it refuses, while a scrub timer for `tank` is allowed

#### Scenario: No free arguments

- **WHEN** a request names a unit, path, calendar or command
- **THEN** the protocol cannot express it and the helper refuses the message

#### Scenario: Grant withdrawn

- **WHEN** the helper restarts without `--schedules`
- **THEN** existing schedules keep running and can no longer be changed in Zino
