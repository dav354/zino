# live-metrics Specification Changes

## MODIFIED Requirements

### Requirement: Metric history in memory

`serve` SHALL keep averages and peaks of CPU, memory, disk and network load for an hour, 6 hours, a day, a week and a month in a fixed amount of memory and SHALL offer them to signed-in sessions.

#### Scenario: Open the dashboard later

- **WHEN** `serve` ran without an open dashboard and the operator then signs in
- **THEN** the charts already show the load since the start

#### Scenario: Range cannot be loaded

- **WHEN** the operator chooses another range and its history cannot be loaded
- **THEN** the charts keep the old range and the status names it

#### Scenario: Small and large rates

- **WHEN** an interface or a disk carries a few KiB/s, or a device is switched off
- **THEN** the axis ends at the next power of two above the largest value shown, but not below 4 KiB/s

#### Scenario: Load of single devices

- **WHEN** the operator opens the disks or interfaces of a chart
- **THEN** the same chart shows one line per physical disk or per interface in its own color, each of which can be hidden, and only then the dashboard requests their history

#### Scenario: Load of a pool

- **WHEN** the operator opens a pool or one of its disks
- **THEN** the chart adds up only the disks of that pool or shows that disk, and only their history is requested

#### Scenario: Interrupted measurement

- **WHEN** a reading failed or the host was suspended
- **THEN** the chart shows a gap instead of zero or a connecting line

#### Scenario: Short peak

- **WHEN** a short peak falls into a long range
- **THEN** the range still shows its height above the line and names the highest one

#### Scenario: Restart

- **WHEN** `serve` restarts
- **THEN** the history starts empty and says since when it measures

#### Scenario: Memory with a large ARC

- **WHEN** the ARC holds most of the memory
- **THEN** the memory chart shows the ARC apart from other used memory, names the free rest and marks the ARC limit
