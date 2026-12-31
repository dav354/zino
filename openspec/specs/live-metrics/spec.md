# live-metrics Specification

## Purpose

How the dashboard reads current ARC, CPU, pressure, network and disk load without escalation, shares the latest sample among dashboards and keeps a history in memory.

## Requirements

### Requirement: Current Linux measurements

The collector SHALL read fixed, bounded sources without escalation, preserve independent errors and derive rates only from comparable samples.

#### Scenario: Known counter deltas

- **WHEN** a fixture has an ARC size and target, 25 busy ticks out of 100, a memory pressure average of 1.5 percent and 4096 additional RX bytes over two seconds
- **THEN** the reading reports the ARC byte values, 25 percent CPU busy, the labeled pressure window and 2048 RX bytes/s

#### Scenario: Independent device rates

- **WHEN** two samples list a disk, its partition, a zvol, a removable drive, a device without I/O since boot, loopback and another interface
- **THEN** reads and writes appear in bytes/s for the disk and for the zvol, which is marked as virtual, only, the other interface keeps its own RX and TX rates, no partition, removable or idle device or loopback appears, and the totals leave out the zvol because its I/O repeats that of the disk

#### Scenario: Missing baseline or reset

- **WHEN** a counter is new, decreases, belongs to a replaced device or has no positive elapsed interval
- **THEN** that rate is unknown until a valid pair exists, while a valid unchanged counter yields zero

#### Scenario: Partial source failure

- **WHEN** ARC is denied or a pressure file is missing, malformed, oversized or slow
- **THEN** the affected source reports a sanitized error, valid readings remain available and no privileged retry runs

#### Scenario: Stacked devices

- **WHEN** a bridge or a software RAID passes on the traffic of a network card or a disk
- **THEN** the totals count that traffic once, and in a container without any hardware interface they use the visible ones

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
- **THEN** the history starts empty, says since when it measures and covers the time before, so that it does not look like zero

#### Scenario: Read a moment

- **WHEN** the operator points at a chart
- **THEN** one line crosses all charts and names the time and the values there, while the legends keep the current values

#### Scenario: Size of the window

- **WHEN** the dashboard opens in a small, a large and a very tall window
- **THEN** the charts keep a smallest height and scroll, fill the free height, and stop growing at a limit

#### Scenario: Memory with a large ARC

- **WHEN** the ARC holds most of the memory
- **THEN** the memory chart shows the ARC apart from other used memory, names the free rest and marks the ARC limit

### Requirement: One metrics stream for every dashboard

The metrics stream SHALL share the latest sample among authorized subscribers, continue sampling without subscribers and leave task replay independent.

#### Scenario: Two dashboards and a task-only page

- **WHEN** two dashboards subscribe and then both close while another page still observes tasks
- **THEN** each interval uses one metrics collection for both dashboards, and sampling continues at the same rate after the last subscriber leaves

#### Scenario: Many tabs

- **WHEN** seven dashboards are open and one of them is visible
- **THEN** only the visible one holds streams, and a tab shown again starts from current values

#### Scenario: Lag and reconnect

- **WHEN** a client stalls for more than 64 samples or reconnects after a pause
- **THEN** it receives a current sample without a backlog, a pause does not contribute to rates and the retained task events are unaffected

#### Scenario: Missing or expired session

- **WHEN** a client requests live metrics without a session or its session expires or ends during streaming
- **THEN** no anonymous request starts a read, delivery stops on session loss and the stream itself never extends the session
