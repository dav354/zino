## ADDED Requirements

### Requirement: Grants for the host

The helper SHALL control services, power, clock and name only with the option for each, and services only from its fixed list.

#### Scenario: Other unit

- **WHEN** a request names `ssh.service`
- **THEN** it is refused and nothing runs

#### Scenario: One option

- **WHEN** the helper has `--services` only
- **THEN** a shutdown is refused
