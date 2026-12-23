## ADDED Requirements

### Requirement: Metric history in memory

`serve` SHALL keep averages and peaks of CPU, memory, disk and network load for an hour, 6 hours, a day, a week and a month in a fixed amount of memory and SHALL offer them to signed-in sessions.

#### Scenario: Open the dashboard later

- **WHEN** `serve` ran without an open dashboard and the operator then signs in
- **THEN** the charts already show the load since the start

#### Scenario: Interrupted measurement

- **WHEN** a reading failed or the host was suspended
- **THEN** the chart shows a gap instead of zero or a connecting line

#### Scenario: Short peak

- **WHEN** a short peak falls into a long range
- **THEN** the range still shows its height next to the average

#### Scenario: Restart

- **WHEN** `serve` restarts
- **THEN** the history starts empty and says since when it measures

#### Scenario: Memory with a large ARC

- **WHEN** the ARC holds most of the memory
- **THEN** the memory chart shows the ARC apart from other used memory and names the free rest and the ARC limits

## MODIFIED Requirements

### Requirement: Shared dashboard stream

The metrics stream SHALL share the latest sample among authorized subscribers, continue sampling without subscribers and leave task replay independent.

#### Scenario: Two dashboards and a task-only page

- **WHEN** two dashboards subscribe and then both close while another page still observes tasks
- **THEN** each interval uses one metrics collection for both dashboards, and sampling continues at the same rate after the last subscriber leaves

#### Scenario: Lag and reconnect

- **WHEN** a client stalls for more than 64 samples or reconnects after a pause
- **THEN** it receives a current sample without a backlog, a pause does not contribute to rates and the retained task events are unaffected

#### Scenario: Missing or expired session

- **WHEN** a client requests live metrics without a session or its session expires or ends during streaming
- **THEN** no anonymous request starts a read, delivery stops on session loss and the stream itself never extends the session

#### Scenario: Demo isolation

- **WHEN** the demo dashboard subscribes
- **THEN** only synthetic measurements are sent and no native collector starts
