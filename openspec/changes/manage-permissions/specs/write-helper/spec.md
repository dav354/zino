## ADDED Requirements

### Requirement: Grant for accounts

The helper SHALL change accounts and groups only with `--accounts`. File permissions SHALL need `--shares` and a filesystem inside the dataset grant.

#### Scenario: Existing helper command

- **WHEN** a helper runs without `--accounts`
- **THEN** it refuses every account and group request

#### Scenario: Filesystem outside the grant

- **WHEN** a request changes permissions of a filesystem outside the dataset grant
- **THEN** the helper refuses it and changes nothing
