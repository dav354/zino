## MODIFIED Requirements

### Requirement: Read-only enforcement below the browser

The explorer SHALL reject storage and host mutations at every reachable backend boundary, except allowlisted maintenance and scoped dataset operations that a signed-in session applies through a reviewed plan in `serve` without `--read-only` and that a running helper accepts.

#### Scenario: Direct write request

- **WHEN** an authenticated client attempts a property change without a reviewed plan, a feature upgrade or any operation outside the allowlist, or any write in read-only mode
- **THEN** the operation is rejected without dispatching a mutating command or privileged write request

#### Scenario: Invalid native target

- **WHEN** a request supplies a target that could be interpreted as a command option or refers outside the allowed inventory
- **THEN** the backend rejects it before invoking any host command for that target

#### Scenario: Cross-origin or anonymous write

- **WHEN** a write request lacks a valid session or comes from another origin
- **THEN** it is rejected before a plan is built or the helper is contacted

#### Scenario: Read-only and demo dataset pages

- **WHEN** the operator opens a dataset page in `serve --read-only` or the demo, or posts a dataset change there
- **THEN** neither mode contacts the helper; read-only mode shows its actions as unavailable and refuses direct posts, and the demo applies supported actions only to its synthetic data
