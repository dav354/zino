# cli-previews Specification

## Purpose

How `zfsui plan` shows in a terminal the same read-only preview of a change as the browser, without contacting the helper or applying it.

## Requirements

### Requirement: Read-only plans in the terminal

The CLI SHALL preview each reviewed operation with `zfsui plan` as the calling non-root user, from the same fresh readings and with the same refusals as the browser, and SHALL never contact the helper, store a plan or change the host.

#### Scenario: Same preview as the browser

- **WHEN** a caller runs `zfsui plan set tank/media compression=zstd` and opens the same preview in the browser
- **THEN** both show the same current and proposed values, affected datasets and native command, and the CLI exits 0

#### Scenario: Refused change

- **WHEN** the snapshot name is taken or the value is unsupported
- **THEN** the CLI prints the same reason as the browser on stderr, the observed state on stdout where the browser shows one, and exits 3

#### Scenario: Failed reading or invalid use

- **WHEN** a required reading is denied, or the arguments are invalid
- **THEN** the CLI exits 1 or 2 respectively, without claiming the change is possible

#### Scenario: No side effects

- **WHEN** root runs `zfsui plan`, or a caller runs it while the helper is running
- **THEN** root is refused before any reading, the helper socket is never opened and storage is unchanged
