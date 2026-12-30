## ADDED Requirements

### Requirement: Limited tokens

A token SHALL allow only its scopes and never more than the role of its person and the grants of the helper.

#### Scenario: Snapshot only

- **WHEN** a token for snapshots below `tank/media` asks for one of `tank/vm`
- **THEN** it is refused and nothing runs

#### Scenario: Role withdrawn

- **WHEN** its person loses the role of an administrator
- **THEN** the next use is refused

#### Scenario: Revoked

- **WHEN** a token is revoked
- **THEN** the next request is refused

#### Scenario: Shown once

- **WHEN** the page of the tokens is opened later
- **THEN** it shows name, scope, end and last use, never the token

### Requirement: Tokens and the browser

A token SHALL count only in the header for it, and a request with one SHALL open no page and no session.

#### Scenario: In the address

- **WHEN** a token stands in the query
- **THEN** it does not count

### Requirement: Plan and apply

A change over the API SHALL take a plan and a separate request that applies it, with the checks of the browser.

#### Scenario: Stale plan

- **WHEN** the state changed after the plan
- **THEN** nothing runs and the answer holds the reason

#### Scenario: Destructive

- **WHEN** a plan destroys a dataset
- **THEN** applying it needs the exact name in the request

#### Scenario: Repeat

- **WHEN** the answer is lost and the script applies again with the same key
- **THEN** the change runs once and the answer is the same

#### Scenario: History

- **WHEN** a script takes a snapshot
- **THEN** the history names the person and the token
