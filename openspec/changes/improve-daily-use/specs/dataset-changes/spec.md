## ADDED Requirements

### Requirement: Proposed snapshot name

The form for a snapshot SHALL propose a free name with the date and time of the host, which the operator can change.

#### Scenario: Name of this minute is taken

- **WHEN** the dataset already has a snapshot with the proposed name
- **THEN** the form proposes another one that is free

### Requirement: Record size as text

A record size SHALL be entered as text with a unit, with the usual sizes as suggestions. Zino SHALL accept only powers of two within the limits of the host and the pool.

#### Scenario: Not a power of two

- **WHEN** the operator enters `700K`
- **THEN** the form refuses it and names `512K` and `1M`

### Requirement: Errors of a new dataset at their field

When Zino refuses the values of a new dataset, the form SHALL name the field that is wrong and keep the others.

#### Scenario: One wrong size

- **WHEN** only the quota of a new filesystem cannot be read
- **THEN** the message names the quota, and the form keeps every value
