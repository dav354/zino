## MODIFIED Requirements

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
