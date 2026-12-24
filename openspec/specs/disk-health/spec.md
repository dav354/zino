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
