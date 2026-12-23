# write-helper Specification

## Purpose

Which local account the foreground helper serves and how it checks each requested operation against native pool state before running it as root.

## Requirements

### Requirement: Helper for the invoking account only

`zino helper` SHALL run in the foreground under `sudo`, serve only the account that invoked it over a local socket, keep no state outside `/run` and refuse to serve root.

#### Scenario: Started through sudo

- **WHEN** `alice` runs `sudo zino helper`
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
- **THEN** it answers `hello` and disk readings, and refuses every operation that changes something

### Requirement: Explicit dataset write scope

The helper SHALL allow dataset operations only for an explicitly selected existing dataset and its descendants. It SHALL bind that scope to the startup name, pool GUID and dataset GUID and independently revalidate the scope, target identities and native preconditions before each write.

#### Scenario: Existing sudo rule

- **WHEN** the operator can invoke only `zino helper` and `zino helper --read-only` through sudo
- **THEN** neither command accepts a dataset write even from the authorized UID, and the original maintenance permissions are unchanged

#### Scenario: Missing or invalid scope

- **WHEN** `--datasets` names a missing, invalid or ambiguous root, or its identity cannot be read
- **THEN** the helper refuses startup without serving a broader grant

#### Scenario: Exact component boundary

- **WHEN** the helper serves `--datasets tank/media`
- **THEN** it accepts otherwise valid operations on `tank/media` and `tank/media/photos` but rejects writes to `tank`, `tank/media-old`, another pool or a forged out-of-scope descendant, including direct socket requests

#### Scenario: Scope or target replaced

- **WHEN** the scope root is renamed or replaced while the helper runs, or a planned target has a different GUID at apply
- **THEN** the helper rejects the request without writing to either the old or the replacement dataset

#### Scenario: Independent native checks

- **WHEN** an authorized peer requests an unsupported operation, sends invalid property or snapshot inputs, omits required evidence or supplies a subtree that disagrees with the helper's fresh reading
- **THEN** the helper runs no mutation and reports a sanitized refusal

#### Scenario: Helper restarted with less access

- **WHEN** an operator applies a pending dataset plan after the helper restarts read-only, without dataset access or with another scope
- **THEN** the plan cannot run, even if the dataset still exists
