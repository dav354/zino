# disk-health Specification

## Purpose

What the page of one disk shows and how its SMART data is read without disturbing the disk.

## Requirements

### Requirement: Health of a disk

The explorer SHALL have a page for each disk of a pool that names it as the pool page does, with the full name in ZFS below, starts with what needs attention, then shows the values the disk reports, its self-tests and the errors ZFS counted. A value the disk does not report SHALL be left out, not shown as zero.

#### Scenario: A disk with unreadable sectors

- **WHEN** a disk reports sectors waiting to be read again
- **THEN** its page names their number and recommends planning a replacement

#### Scenario: No SMART data

- **WHEN** no helper runs, `smartctl` is missing, or the disk offers no SMART data
- **THEN** the page says which of these it is, and still shows what ZFS and the kernel report

### Requirement: Careful reading

The helper SHALL read only disks that its own reading of the pool names, and SHALL NOT wake a sleeping disk or change one.

#### Scenario: A sleeping disk

- **WHEN** the disk is in standby
- **THEN** the page says so instead of waking it

#### Scenario: Not a member

- **WHEN** a request names a device that is not an open disk of the pool
- **THEN** the helper refuses it and runs nothing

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
