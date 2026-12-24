## ADDED Requirements

### Requirement: Choose the mountpoint

Zino SHALL let the operator choose the mountpoint of a granted filesystem and SHALL refuse any path whose use could hide data or directories of the system.

#### Scenario: A free path

- **WHEN** the operator chooses a missing path below directories that belong to root and only root can write to
- **THEN** the filesystem is mounted there and the page shows the new path

#### Scenario: A path in use

- **WHEN** the path is a directory with contents, a symlink, or in a directory of the system, belongs to another dataset or lies below a directory that someone other than root can change
- **THEN** the helper refuses it before anything changes

#### Scenario: A shared filesystem

- **WHEN** Zino shares the filesystem or a child that would move along
- **THEN** the change is refused and names that share

#### Scenario: Children

- **WHEN** other filesystems inherit the mountpoint
- **THEN** the review lists where each of them moves

#### Scenario: A busy filesystem

- **WHEN** a program uses the filesystem or one that would move along
- **THEN** nothing moves and the page names the filesystem
