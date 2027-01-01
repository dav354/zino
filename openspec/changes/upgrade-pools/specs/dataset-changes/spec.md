## ADDED Requirements

### Requirement: Pool upgrade

The explorer SHALL upgrade a pool only after a review that names each feature, says that the step cannot be undone and asks for the exact name of the pool.

#### Scenario: Boot pool

- **WHEN** the pool holds `/boot`
- **THEN** the review warns that the boot loader may no longer read it, and the operator may continue

#### Scenario: Older system

- **WHEN** a feature came with OpenZFS 2.3
- **THEN** the review says that earlier releases can no longer import the pool

#### Scenario: Changed meanwhile

- **WHEN** a feature was enabled in a shell after the review
- **THEN** nothing runs and the new review shows the rest

#### Scenario: Some features fail

- **WHEN** the command ends with an error
- **THEN** the result lists what is enabled now

#### Scenario: Suspended pool

- **WHEN** the health of the pool is `SUSPENDED`, at the review or when the helper is about to start the command
- **THEN** nothing runs, because the command cannot succeed, and the page names `zpool clear` for the time when the devices are back
