# disk-health Specification Changes

## ADDED Requirements

### Requirement: Temperatures at a glance

The dashboard and the pool page SHALL show the temperatures of the disks of a pool while a helper runs. Reading them SHALL NOT delay a page, wake a disk or happen without an open page, and SHALL ask each disk at most once in 10 minutes.

#### Scenario: First visit

- **WHEN** the operator opens the dashboard and no temperature is known yet
- **THEN** the page appears at once, and the temperatures follow without a reload

#### Scenario: Visit again

- **WHEN** the operator opens the pool page within 10 minutes
- **THEN** it shows the known temperatures and the helper reads no disk

#### Scenario: Nothing to show

- **WHEN** no helper runs, `serve` is read-only, or a disk sleeps or reports no temperature
- **THEN** its place stays empty and no error appears

### Requirement: Temperature history of a disk

The page of a disk SHALL draw the temperature history that the disk itself recorded, if it has one.

#### Scenario: Disk with a record

- **WHEN** a SATA disk returns its temperature history
- **THEN** its page draws it with an axis in °C and the time it covers, and a gap in the record stays a gap
