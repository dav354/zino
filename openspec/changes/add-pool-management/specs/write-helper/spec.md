## ADDED Requirements

### Requirement: Pool and disk grants

The helper SHALL allow pool and device operations only on pools named with `--pool` and SHALL let a disk join a pool only if it was named with `--disk`. It SHALL bind each imported pool to its GUID and each disk to its resolved device, serial and WWN at startup and check them again before each write.

#### Scenario: Existing grants

- **WHEN** the helper runs as `helper`, `helper --read-only` or `helper --datasets tank/media`
- **THEN** it refuses every pool and device operation, including direct socket requests

#### Scenario: Disk outside the grant

- **WHEN** a request names a disk that was not granted, a partition, a `/dev/sdX` path or a by-id link that now resolves to another disk
- **THEN** the helper refuses without writing to any disk

#### Scenario: Missing grant at startup

- **WHEN** a granted by-id link does not exist or points to a partition
- **THEN** the helper refuses to start

### Requirement: Protected disks

The helper SHALL refuse any operation that writes to a disk holding a root, boot or swap device, a mounted filesystem, a member of any pool, an LVM, MD or device-mapper holder, a partition table or a filesystem signature, regardless of its grants.

#### Scenario: System disk granted by mistake

- **WHEN** the operator grants the system disk with `--disk` and requests a pool on it
- **THEN** both the preview and the helper refuse and name the reason

#### Scenario: Unknown protection state

- **WHEN** the helper cannot determine whether a disk is in use
- **THEN** it treats the disk as protected
