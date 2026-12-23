## ADDED Requirements

### Requirement: Rewrite existing files

The explorer SHALL offer to rewrite the files of a mounted filesystem, on its own and together with a new compression, if the installed OpenZFS has `zfs rewrite`.

#### Scenario: Compression for existing files

- **WHEN** the operator changes the compression and includes existing files
- **THEN** the review shows both commands and the space snapshots can take, and the rewrite starts after the property is set

#### Scenario: Incremental backups

- **WHEN** the pool has the feature `physical_rewrite` enabled
- **THEN** the rewrite keeps the birth times of the blocks, so that the next incremental send leaves them out, and the review says that its first use activates the feature

#### Scenario: Older OpenZFS

- **WHEN** the installed OpenZFS has no `zfs rewrite`
- **THEN** the explorer does not offer it, and a direct request is refused

### Requirement: Change the record size of existing files

The explorer SHALL copy a filesystem to a new one with the chosen record size, compare both and swap their names. It SHALL keep the original.

#### Scenario: Verified copy

- **WHEN** the copy matches the original
- **THEN** the new filesystem has the name, mountpoint and local properties of the original, which stays unmounted under a name ending in `-old`

#### Scenario: Shared dataset

- **WHEN** OpenZFS shares the original over NFS or SMB
- **THEN** the copy is not shared before the swap, and the dataset is shared again after the swap or a failed swap

#### Scenario: Property changed during the work

- **WHEN** a property of the original changes before the swap
- **THEN** the work fails, and the original keeps its name and the change

#### Scenario: Copy fails or differs

- **WHEN** a step fails, or the comparison finds a difference
- **THEN** the original is mounted writable under its own name, and the task names the reason

#### Scenario: Programs write or read

- **WHEN** a program has a file open for writing
- **THEN** the work ends before anything is copied
- **WHEN** a program still uses the original after the comparison
- **THEN** the work waits until it can be unmounted

#### Scenario: Unsupported dataset

- **WHEN** the dataset is a pool root or a volume, or has children, a reservation or a key of its own
- **THEN** the review is refused with the reason

### Requirement: Observe and stop long work

The helper SHALL run one job on files at a time and SHALL report and stop it only within the dataset grant.

#### Scenario: Stop

- **WHEN** the operator stops the work
- **THEN** the task ends as cancelled and the original is writable under its own name

#### Scenario: Second job

- **WHEN** a job runs and another is requested
- **THEN** the second is refused and the first goes on

#### Scenario: Helper ends during a job

- **WHEN** the helper stops while a job runs
- **THEN** the next helper reports an unknown outcome for it
