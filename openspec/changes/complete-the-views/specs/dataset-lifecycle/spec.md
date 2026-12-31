## ADDED Requirements

### Requirement: Mount and unmount

The explorer SHALL mount and unmount a filesystem after a review that names its children, shares and open files.

#### Scenario: Open files

- **WHEN** a program uses the filesystem
- **THEN** ZFS refuses, and the result names the programs that Zino can see

#### Scenario: Directory not empty

- **WHEN** the mountpoint holds files
- **THEN** the review warns that they become hidden

#### Scenario: Shared

- **WHEN** the filesystem is shared
- **THEN** the review names the shares that lose their directory
