## ADDED Requirements

### Requirement: Foreground operation with existing accounts

The manual explorer SHALL use a local-only listener, require successful PAM authentication, account checks and authorization for real inventory, and run without provisioning users, groups, services, credential sources or host configuration.

#### Scenario: Existing authorized Linux user

- **WHEN** an authorized existing user starts the foreground explorer and passes the login checks
- **THEN** the user can read permitted inventory without a new account, service installation or separate web password

#### Scenario: Rejected or unavailable login

- **WHEN** PAM is unavailable, the account is locked, credentials are wrong or the authenticated user is not authorized
- **THEN** host data remains inaccessible, no fallback account is created and diagnostics contain no credentials

#### Scenario: Expired or missing session

- **WHEN** a browser or API client requests real inventory without a valid session, after expiry or after logout
- **THEN** the request returns no host inventory or sensitive details

### Requirement: Read-only enforcement below the browser

The explorer SHALL reject storage and host mutations at every reachable backend boundary regardless of caller role or the presence of the read-only flag.

#### Scenario: Direct write request

- **WHEN** an authenticated client attempts a scrub, property change or feature upgrade through a direct request
- **THEN** the operation is rejected without dispatching a mutating command or privileged write request

#### Scenario: Invalid native target

- **WHEN** a request supplies a target that could be interpreted as a command option or refers outside the allowed inventory
- **THEN** the backend rejects it before invoking any host command for that target

### Requirement: Isolated demo

Demo mode SHALL use only synthetic data and SHALL NOT contact live readers, PAM, helpers, service managers or external integrations.

#### Scenario: Demo on a developer machine

- **WHEN** a user explores fixtures and submits a request attempting to switch to live data
- **THEN** no host call is made and no real host inventory is returned
