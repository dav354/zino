## ADDED Requirements

### Requirement: Begin and end of a problem

While the service runs, Zino SHALL record in the system journal when something begins to need attention, when its severity changes and when it ends, whether or not a page is open. A muted warning SHALL be recorded like any other.

#### Scenario: Nobody watches

- **WHEN** a dataset with a share is unmounted while no page is open
- **THEN** the history names it with a time not more than five minutes later, and the end after it is mounted again

#### Scenario: Restart in between

- **WHEN** the service restarts while a problem lasts
- **THEN** the history has one beginning

#### Scenario: Source not readable

- **WHEN** a reading fails
- **THEN** no problem that depends on it begins or ends

#### Scenario: Muted warning

- **WHEN** a problem begins or ends while its warning is [muted](../../../track-problems/specs/known-pools/spec.md)
- **THEN** the history has the same entries as without that, although the dashboard keeps it out of its list

#### Scenario: Sleeping disk

- **WHEN** a disk sleeps when the look comes
- **THEN** it is not woken

### Requirement: Changes through Zino

The history SHALL show each change made through Zino with time, person, object and result, and SHALL leave out readings.

#### Scenario: Share changed

- **WHEN** `alice` changes the share `media`
- **THEN** the history shows her name, the share and that it was completed

#### Scenario: Secret in a request

- **WHEN** a change sets a password or loads a key
- **THEN** the entry holds neither

### Requirement: Origin of an entry

The history SHALL show an entry as one of Zino only if journald attributes it to the user and the unit that write it.

#### Scenario: Forged entry

- **WHEN** another program writes the same fields
- **THEN** the history does not show it

#### Scenario: Journal in memory only

- **WHEN** the host keeps no journal over a restart
- **THEN** the page says that the history begins at the last start
