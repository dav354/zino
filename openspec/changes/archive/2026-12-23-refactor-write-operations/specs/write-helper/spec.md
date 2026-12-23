## ADDED Requirements

### Requirement: Native writes run to completion

The helper SHALL never terminate a native write it started, SHALL run at most one write at a time and SHALL refuse another write while one runs instead of queueing it. It SHALL keep answering read requests during a write.

#### Scenario: Slow write

- **WHEN** a native write takes longer than the two minutes `serve` waits for the answer
- **THEN** the command completes, the browser reports an unknown outcome and asks the operator to check the state, and nothing is reported as failed

#### Scenario: Helper stops during a write

- **WHEN** the helper is stopped with Ctrl-C, SIGTERM or SIGKILL during a write and started again
- **THEN** the native command completes, and further writes are refused as busy until it ends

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
