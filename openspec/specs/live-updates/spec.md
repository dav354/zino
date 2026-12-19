# live-updates Specification

## Purpose

How clients share native readings and recover a consistent task list after a disconnect or a service restart.

## Requirements

### Requirement: Shared sampling

Each `serve` process SHALL share native readings among all clients and SHALL sample periodically only while a client subscribes to updates.

#### Scenario: Several clients

- **WHEN** two clients follow tasks and load pages at the same time
- **THEN** both receive the same observation time and concurrent page loads share one inventory reading

#### Scenario: No subscribers

- **WHEN** no client subscribes to updates
- **THEN** `serve` runs no periodic host queries

### Requirement: Reconnectable event stream

The event stream SHALL let a client recover a consistent task list after any gap without duplicating or losing running tasks.

#### Scenario: Short disconnect

- **WHEN** a client reconnects to the same process with its last event ID within the retained window
- **THEN** it receives only the missed events and replacing tasks by ID yields no duplicate

#### Scenario: Reconnect after restart

- **WHEN** a client reconnects with an event ID from a previous process
- **THEN** its first event is a snapshot built from a fresh observation

#### Scenario: Slow subscriber

- **WHEN** one subscriber falls behind the bounded queue
- **THEN** it receives a fresh snapshot, memory stays bounded and other subscribers are unaffected

#### Scenario: Two clients and a restart

- **WHEN** a scrub runs, one of two clients closes its browser, `serve` restarts and both clients reconnect
- **THEN** each shows exactly one task for that scrub with the ID it had before and progress not lower than before
