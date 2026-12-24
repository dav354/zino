# explorer-ui Specification Changes

## ADDED Requirements

### Requirement: Local times

Pages SHALL show times short and in the time zone of the browser, with the exact UTC time as tooltip. Without scripts they SHALL show UTC.

#### Scenario: Another time zone

- **WHEN** a browser in Berlin opens a page read at 23:21:51 UTC
- **THEN** it shows 00:21:51, and the tooltip shows the UTC time

#### Scenario: Times without scripts

- **WHEN** scripts are disabled
- **THEN** the same place shows date and time marked as UTC

### Requirement: Redundancy of a pool

The dashboard and the pool page SHALL say how many disks may still fail in the worst case. They SHALL NOT claim more than native status proves, and SHALL say unknown for a layout or state they cannot judge.

#### Scenario: Different groups

- **WHEN** a pool has a RAIDZ2 group and a special mirror, both healthy
- **THEN** the page says that one disk may fail, because the mirror is the weakest group

#### Scenario: Disk lost

- **WHEN** a disk of a RAIDZ1 group is faulted
- **THEN** both pages name the disk and say that the group has no redundancy left and that one more failed disk loses the pool

#### Scenario: Never redundant

- **WHEN** a pool consists of single disks
- **THEN** it says that no disk may fail, without calling this a problem

#### Scenario: Resilver

- **WHEN** a resilver runs
- **THEN** the disks it writes do not count until it ends, and without their names the redundancy is unknown

## MODIFIED Requirements

### Requirement: Dashboard metrics

The dashboard SHALL identify current ARC, CPU, pressure, network and disk readings with units, freshness and source. The page of a pool SHALL show the load of its disks and the page of a disk its own load. Other pages SHALL NOT subscribe to metrics.

#### Scenario: Current and missing values

- **WHEN** a dashboard receives a partial sample
- **THEN** available values show units and sample time, unavailable measurements are distinguished from zero

#### Scenario: Interrupted metrics connection

- **WHEN** the metrics stream disconnects while task updates continue
- **THEN** retained measurements are marked stale until a new sample arrives and neither the task state nor its connection status changes as a result

#### Scenario: Dashboard without scripting

- **WHEN** the operator opens the dashboard or a pool with scripts disabled
- **THEN** the page explains that the charts need scripting, keeps the inventory accessible and requests no metrics stream

### Requirement: Devices of a pool

The pool page SHALL list every device the pool reports with its symbol, model, serial number, size, state, temperature, recent load and error counts, and each group with its role and how many of its disks may fail. It SHALL draw each disk by its medium and width as far as the kernel reports them, and name that kind in text. On narrow screens the table SHALL scroll instead of hiding columns.

#### Scenario: Log, cache and spare

- **WHEN** a pool has special, dedup, log, cache or spare devices beside its data
- **THEN** the page lists them with their role, and a spare that is available does not count as a problem

#### Scenario: Long device names

- **WHEN** a pool names its disks by a long name, such as one from `/dev/disk/by-id`
- **THEN** the page shows the kernel name of a found disk or the end of the long name, tells all disks of the pool apart, and keeps the full name in a tooltip and on the page of the disk
- **AND** commands and links use the name and GUID of ZFS

#### Scenario: Many disks

- **WHEN** a pool has more than twelve disks
- **THEN** a grid of disk symbols by group stands above the table, healthy groups start folded, and groups with a member that is not healthy or has errors start open
- **AND** a choice made by hand survives live updates, and without scripts every group is open

#### Scenario: Sorted devices

- **WHEN** the operator sorts the devices by a column
- **THEN** the disks of a group stay below their group

#### Scenario: Unknown disk

- **WHEN** a device is a file, belongs to a virtual machine or is gone
- **THEN** the page uses a neutral symbol, claims no medium and does not look up a disk that may have taken its name

#### Scenario: Load of a disk

- **WHEN** the operator opens the page after the server has sampled for some time
- **THEN** each disk shows how busy it was during the last hour, and a gap stays a gap
