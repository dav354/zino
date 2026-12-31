## ADDED Requirements

### Requirement: Private socket by default

Run by hand without a port, `serve` SHALL listen only on a socket in the runtime directory of its account, and SHALL accept only that account and root.

#### Scenario: Another account

- **WHEN** another account tries to connect
- **THEN** it cannot

#### Scenario: Left over

- **WHEN** a killed `serve` left its socket behind
- **THEN** the next start replaces it

#### Scenario: Already running

- **WHEN** another `serve` of the account answers on it
- **THEN** the start fails and names that process

#### Scenario: No runtime directory

- **WHEN** `/run/user/UID` does not exist
- **THEN** the start fails and names `--port`

### Requirement: Tunnel

The printed SSH command SHALL lead to a page that works.

#### Scenario: Sign in through the tunnel

- **WHEN** the operator runs the printed command and opens the printed address
- **THEN** sign-in, live updates and changes work
