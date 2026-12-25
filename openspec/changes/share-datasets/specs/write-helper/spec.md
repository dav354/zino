## ADDED Requirements

### Requirement: Grants for shares and SMB accounts

The helper SHALL change shares only with `--shares` and SMB accounts only with `--smb-users`. Neither SHALL be implied by another option. `--shares` also allows a restart of the NFS server.

#### Scenario: Existing helper command

- **WHEN** a helper runs with only `--datasets tank/media`
- **THEN** it refuses share and SMB account requests, also from a client that bypasses `serve`

#### Scenario: Dataset outside the grant

- **WHEN** a request shares a filesystem outside the dataset grant
- **THEN** the helper refuses it and leaves both owned files unchanged

#### Scenario: Shares grant without datasets

- **WHEN** the helper starts with `--shares` but without `--datasets`
- **THEN** it refuses to start and explains why
