# live-metrics Specification

## Purpose

How the dashboard reads current ARC, CPU, pressure, network and disk load without escalation and shares the latest sample among dashboards.

## Requirements

### Requirement: Current Linux measurements

The collector SHALL read fixed, bounded sources without escalation, preserve independent errors and derive rates only from comparable samples.

#### Scenario: Known counter deltas

- **WHEN** a fixture has an ARC size and target, 25 busy ticks out of 100, a memory pressure average of 1.5 percent and 4096 additional RX bytes over two seconds
- **THEN** the reading reports the ARC byte values, 25 percent CPU busy, the labeled pressure window and 2048 RX bytes/s

#### Scenario: Independent device rates

- **WHEN** two samples list a disk, its partition, a zvol, a removable drive, a device without I/O since boot, loopback and another interface
- **THEN** reads and writes appear in bytes/s for the disk and the marked zvol only, the other interface keeps its own RX and TX rates, and no partition, removable or idle device, loopback or total appears

#### Scenario: Missing baseline or reset

- **WHEN** a counter is new, decreases, belongs to a replaced device or has no positive elapsed interval
- **THEN** that rate is unknown until a valid pair exists, while a valid unchanged counter yields zero

#### Scenario: Partial source failure

- **WHEN** ARC is denied or a pressure file is missing, malformed, oversized or slow
- **THEN** the affected source reports a sanitized error, valid readings remain available and no privileged retry runs

### Requirement: Shared dashboard stream

The metrics stream SHALL share the latest sample among authorized subscribers, stop periodic work without subscribers and leave task replay independent.

#### Scenario: Two dashboards and a task-only page

- **WHEN** two dashboards subscribe and then both close while another page still observes tasks
- **THEN** each interval uses one metrics collection for both dashboards and no further periodic metric reads occur after the last metrics subscriber leaves

#### Scenario: Lag and reconnect

- **WHEN** a client stalls for more than 64 samples or reconnects after an idle gap
- **THEN** it receives a current sample without a backlog, idle time does not contribute to rates and the retained task events are unaffected

#### Scenario: Missing or expired session

- **WHEN** a client requests live metrics without a session or its session expires or ends during streaming
- **THEN** no anonymous request starts a read, delivery stops on session loss and the stream itself never extends the session

#### Scenario: Demo isolation

- **WHEN** the demo dashboard subscribes
- **THEN** only synthetic measurements are sent and no native collector starts
