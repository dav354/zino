# write-helper Specification

## Purpose

Which local account the foreground helper serves and how it checks each requested operation against native pool state before running it as root.

## Requirements

### Requirement: Helper for the invoking account only

`zfsui helper` SHALL run in the foreground under `sudo`, serve only the account that invoked it over a local socket, persist nothing and refuse to serve root.

#### Scenario: Started through sudo

- **WHEN** `alice` runs `sudo zfsui helper`
- **THEN** a socket reachable only by `alice` appears, a request from `alice`'s `serve` is answered and the socket disappears when the helper stops

#### Scenario: Wrong peer or no sudo

- **WHEN** another account connects to the socket, root starts the helper without sudo, or sudo reports UID 0
- **THEN** the connection is refused or the helper does not start, and no command runs

#### Scenario: Helper missing

- **WHEN** a signed-in operator requests a maintenance preview without a running helper
- **THEN** the preview explains how to start one, no write is attempted and inventory and tasks still load

### Requirement: Typed operations only

The helper SHALL accept only versioned, allowlisted operations, validate the target and expected state against its own fresh reading and run a fixed argument vector without a shell.

#### Scenario: Malformed or unknown request

- **WHEN** a peer sends invalid JSON, an unknown version, field or operation, or a pool name starting with `-`
- **THEN** the helper refuses with a fixed reason and runs no command

#### Scenario: Unknown pool or changed identity

- **WHEN** the named pool is not imported or its GUID differs from the request
- **THEN** the helper refuses without running a command

#### Scenario: Read-only helper

- **WHEN** the helper was started with `--read-only`
- **THEN** it answers `hello` and refuses every operation
