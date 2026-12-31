## ADDED Requirements

### Requirement: Filter of the tree

The tree SHALL show only entries that match a typed text, with their parents, and SHALL say how many match.

#### Scenario: Nothing matches

- **WHEN** no entry matches
- **THEN** the tree says so and Escape brings everything back

### Requirement: Entries survive

A form SHALL NOT lose what was typed through an expired session or a single press of Escape.

#### Scenario: Session expired

- **WHEN** the session ends while a form is open
- **THEN** after signing in as the same person the form is back with its entries, except for secrets

#### Scenario: Escape

- **WHEN** Escape is pressed in a form with entries
- **THEN** the page asks before it closes

### Requirement: Task details

Each task SHALL open its details with a button and with a double click.

#### Scenario: Finished scrub

- **WHEN** a finished scrub is opened
- **THEN** duration, bytes, repairs, errors and the unit or person that started it are shown

### Requirement: Facts of a pool

The pool page SHALL show fragmentation, compression ratio and the average latency of each disk in the last hour.

#### Scenario: Idle disk

- **WHEN** a disk had no requests
- **THEN** its latency is empty and not zero

#### Scenario: Faulted disk

- **WHEN** the kernel name of a faulted disk now belongs to another one
- **THEN** the page names the recorded path and the GUID

### Requirement: Explained tuning

Where a measurement speaks for another setting, the page SHALL name the measurement, the cost and the setting, and SHALL change nothing.

#### Scenario: Small ARC

- **WHEN** the hit rate stays low while memory is free
- **THEN** the ARC limit shows both numbers

### Requirement: Missing packages

The settings SHALL list each feature that is hidden because a package is missing, with the name of the package.

#### Scenario: No sanoid

- **WHEN** sanoid is not installed
- **THEN** the settings name it, and no other page offers scheduled snapshots
