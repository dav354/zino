## ADDED Requirements

### Requirement: Settings of the person who asks

The helper SHALL read and write the settings of a person in a thread with the user, groups and rights of that person, only at the fixed path below the home that the account database names. It SHALL accept only known keys with valid values, up to 64 KiB, and SHALL allow this without a grant.

#### Scenario: Link to a foreign file

- **WHEN** the file, or a directory on the way to it, is a link to a place that the person cannot write
- **THEN** the write is refused and nothing there changes

#### Scenario: Viewer

- **WHEN** a person who may only look saves a theme
- **THEN** the file of that person changes, and every other change stays refused

#### Scenario: Unknown key

- **WHEN** a request names a key that Zino does not know
- **THEN** the helper refuses it and writes nothing
