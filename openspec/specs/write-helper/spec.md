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
- **THEN** it answers `hello` and the readings of disks and shares, and refuses every operation that changes something

### Requirement: Explicit dataset write scope

The helper SHALL allow dataset operations only for an explicitly selected existing dataset and its descendants. It SHALL bind that scope to the granted name and to the pool GUID and dataset GUID that it finds first, never to another dataset later, and independently revalidate the scope, target identities and native preconditions before each write.

#### Scenario: Existing sudo rule

- **WHEN** the operator can invoke only `zino helper` and `zino helper --read-only` through sudo
- **THEN** neither command accepts a dataset write even from the authorized UID, and the original maintenance permissions are unchanged

#### Scenario: Missing scope

- **WHEN** `--datasets` names a missing root, or its identity cannot be read
- **THEN** the helper names it, serves everything else without a broader grant, and accepts changes there once the root is readable, without a restart

#### Scenario: Invalid name

- **WHEN** `--datasets` names no possible filesystem or volume
- **THEN** the helper exits with status 2 and serves nothing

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

### Requirement: Grants for shares and SMB accounts

The helper SHALL change shares only with `--shares` and SMB accounts only with `--smb-users`. Neither SHALL be implied by another option. [ADR 0033](../../../docs/decisions/0033-share-grants-and-smb-passwords.md) lists what each allows.

#### Scenario: Helper without a share grant

- **WHEN** a helper runs with only `--datasets tank/media`
- **THEN** it refuses share and SMB account requests, also from a client that bypasses `serve`

#### Scenario: Dataset outside the grant

- **WHEN** a request shares a filesystem outside the dataset grant
- **THEN** the helper refuses it and leaves both owned files unchanged

#### Scenario: Shares grant without datasets

- **WHEN** the helper starts with `--shares` but without `--datasets`
- **THEN** it refuses to start and explains why

### Requirement: Grant for accounts

The helper SHALL change accounts and groups only with `--accounts`. File permissions SHALL need `--shares` and a filesystem inside the dataset grant.

#### Scenario: Helper without the account grant

- **WHEN** a helper runs without `--accounts`
- **THEN** it refuses every account and group request

#### Scenario: Filesystem outside the grant

- **WHEN** a request changes permissions of a filesystem outside the dataset grant
- **THEN** the helper refuses it and changes nothing

### Requirement: Grant for an upgrade

The helper SHALL upgrade only a pool named with `--pool-upgrade`.

#### Scenario: Other pool

- **WHEN** the option names `tank` and the request `backup`
- **THEN** it is refused and nothing runs

### Requirement: Native writes run to completion

The helper SHALL never terminate a native write it started, SHALL run at most one write at a time and SHALL refuse another write while one runs instead of queueing it. It SHALL keep answering read requests during a write.

#### Scenario: Slow write

- **WHEN** a native write takes longer than the two minutes `serve` waits for the answer
- **THEN** the command completes, the browser reports an unknown outcome and asks the operator to check the state, and nothing is reported as failed

#### Scenario: Helper stops during a write

- **WHEN** the helper is stopped with Ctrl-C, SIGTERM or SIGKILL during a write and started again
- **THEN** the native command completes, and further writes are refused as busy until it ends

#### Scenario: Helper stops during a change with several steps

- **WHEN** the helper is stopped with Ctrl-C or SIGTERM after it replaced a file and before the server took it
- **THEN** it accepts no further request, finishes the change or brings the former file back, and ends after at most 60 seconds

#### Scenario: Second write during a write

- **WHEN** a write request arrives while another write runs
- **THEN** the helper refuses it as busy without running a command, and the first write is unaffected

#### Scenario: Reads during a write

- **WHEN** a dataset page loads, or a comparison or restore preview is requested, while a write runs
- **THEN** the helper answers it without waiting for the write

#### Scenario: Slow comparison

- **WHEN** the native comparison does not finish within its read limit
- **THEN** the helper reports a timed-out reading, not a failed or empty comparison

### Requirement: Uniform dataset write checks

The helper SHALL apply the same grant, subtree and pool checks to every dataset write before its operation-specific checks.

#### Scenario: Snapshot on a read-only pool

- **WHEN** a snapshot request reaches the helper for a pool imported read-only
- **THEN** the helper refuses it as unsupported without running a command

### Requirement: File access inside the dataset grant

The helper SHALL read changed names and copy single files only below the mountpoint of a granted, mounted filesystem, resolving each path without symlinks or mount crossings, and SHALL never replace an existing entry. A restore SHALL publish the target name only after the copy and metadata have been verified.

#### Scenario: Path escapes

- **WHEN** a request names `..`, an absolute path, a symlink in any component or a path through another mounted filesystem
- **THEN** the helper refuses without opening the target

#### Scenario: Race with the target

- **WHEN** the target name is created between preview and apply
- **THEN** the copy fails without changing the existing entry

### Requirement: Secret input

The helper SHALL accept an encryption passphrase only in the request that uses it, pass it to the native command on standard input and keep it out of logs, responses, process arguments and history.

#### Scenario: Passphrase handling

- **WHEN** an encrypted filesystem is created or a key is loaded or changed
- **THEN** the passphrase appears in no log, response, plan, process argument list or pool history entry
