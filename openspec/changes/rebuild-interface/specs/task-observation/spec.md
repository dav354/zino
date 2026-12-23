## ADDED Requirements

### Requirement: Results of zfsui operations

The task panel SHALL list operations applied through zfsui with time, account, target and outcome, separate from observed native work and without secrets.

#### Scenario: Snapshot created in the browser

- **WHEN** an operator applies a snapshot plan
- **THEN** the panel shows the operation with origin zfsui, the account, the target and its verified result on every open page

#### Scenario: Unknown outcome

- **WHEN** the helper does not answer a write in time, cannot read the result back, or the browser closes the request first
- **THEN** the panel shows the outcome as unknown, not as failed or completed

#### Scenario: Restart

- **WHEN** `serve` restarts
- **THEN** earlier results are gone and native work is rediscovered
