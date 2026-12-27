## ADDED Requirements

### Requirement: History survives a restart of the service

The installed service SHALL save the metric history to one file of limited size and load it at start. A foreground run SHALL write no file.

#### Scenario: Reboot

- **WHEN** the host restarts
- **THEN** the charts show the time before, with a gap for the downtime

#### Scenario: Crash

- **WHEN** the service is killed
- **THEN** at most the last ten minutes are missing, and the file is never half written

#### Scenario: Unreadable file

- **WHEN** the file is damaged or comes from another version
- **THEN** the service starts with an empty history and logs why

#### Scenario: Disk full

- **WHEN** the history cannot be saved
- **THEN** the interface keeps working and the failure is logged
