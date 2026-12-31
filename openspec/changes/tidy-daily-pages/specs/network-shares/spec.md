## ADDED Requirements

### Requirement: Options by their names

The forms for NFS exports and SMB shares SHALL name each option as its server does, followed by what it does. A choice between two options SHALL show both names.

#### Scenario: Faster writes

- **WHEN** the operator exports a filesystem
- **THEN** the form offers `sync` and `async` and says that with `async` confirmed data is lost when the power fails

#### Scenario: Fixed options

- **WHEN** the operator exports a filesystem
- **THEN** the form names the options that Zino always sets
