## ADDED Requirements

### Requirement: Grants for the host

The helper SHALL control services, power, clock and name only with the option for each, and services only from its fixed list.

#### Scenario: Other unit

- **WHEN** a request names `ssh.service`
- **THEN** it is refused and nothing runs

#### Scenario: One option

- **WHEN** the helper has `--services` only
- **THEN** a shutdown is refused

### Requirement: Restart and shutdown

With `--power` the helper SHALL call only `systemctl reboot` or `systemctl poweroff`, without further arguments. It SHALL refuse while a native write or a job on files runs.

#### Scenario: Copy in progress

- **WHEN** Zino copies the files of a dataset to a new record size
- **THEN** the helper refuses and names the job

#### Scenario: Bypassing serve

- **WHEN** a client on the socket asks for a restart without the grant, or with additional arguments
- **THEN** the helper refuses and the journal names the attempt

#### Scenario: Lock of another program

- **WHEN** a program holds a lock of systemd against shutdown
- **THEN** the host keeps running and the answer names the program
