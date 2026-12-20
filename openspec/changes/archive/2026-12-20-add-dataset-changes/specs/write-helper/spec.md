## ADDED Requirements

### Requirement: Explicit dataset write scope

The helper SHALL allow dataset operations only for an explicitly selected existing dataset and its descendants. It SHALL bind that scope to the startup name, pool GUID and dataset GUID and independently revalidate the scope, target identities and native preconditions before each write.

#### Scenario: Existing sudo rule

- **WHEN** the operator can invoke only `zfsui helper` and `zfsui helper --read-only` through sudo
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
