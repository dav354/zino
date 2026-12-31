## ADDED Requirements

### Requirement: One verdict about a disk

The dashboard, the pool page and the page of a disk SHALL judge SMART values alike. None of them SHALL call a disk healthy that has findings.

#### Scenario: Online with findings

- **WHEN** ZFS reports a disk as `ONLINE` and SMART speaks against it
- **THEN** the pool page and the disks of the pool on the dashboard say that it has SMART findings, and its page names them
