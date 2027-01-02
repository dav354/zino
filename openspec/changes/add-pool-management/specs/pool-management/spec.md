## ADDED Requirements

### Requirement: Disk inventory

The explorer SHALL list whole disks with by-id path, serial or WWN, size, logical and physical sector size, rotation and transport, and SHALL show for each why it cannot be used, without a helper.

#### Scenario: System and pooled disks

- **WHEN** the host has a system disk, a disk in `tank`, a partitioned disk and two blank disks
- **THEN** only the blank disks are available, and the others show their protection reason

#### Scenario: Unreadable disk information

- **WHEN** a disk reading fails or lacks an identity
- **THEN** the disk is shown as unavailable instead of blank

### Requirement: Create pools with a layout comparison

The explorer SHALL create mirror and RAIDZ pools from granted, available disks after showing, for each layout possible with the selected disks, usable capacity, how many devices may fail and how the pool can grow, and SHALL require typing the pool name.

#### Scenario: Compare and create

- **WHEN** the operator selects four granted blank disks and compares layouts
- **THEN** two mirrors, RAIDZ1 and RAIDZ2 show capacity and failure tolerance computed from the disk sizes, and the chosen pool is created with by-id paths and the reviewed mountpoint

#### Scenario: Mixed or unsuitable disks

- **WHEN** the selected disks differ in size, sector size or transport, or SMART reports a failure
- **THEN** the comparison states the effect and the evidence; a SMART failure blocks the disk unless the check is unavailable, which is reported as unknown

#### Scenario: Refused disk

- **WHEN** a selected disk is protected or not granted
- **THEN** no plan is issued

### Requirement: Import and export

The explorer SHALL import a granted pool by GUID without mounting its datasets and SHALL export a granted pool after showing mounted datasets, active shares, swap volumes and running work, requiring the pool name to be typed.

#### Scenario: Export and import again

- **WHEN** the operator exports an idle granted pool and imports it again
- **THEN** native readings show the same pool GUID and datasets, and no dataset is mounted until the operator applies the mount step or mounts it natively

#### Scenario: Mount after import

- **WHEN** the operator reviews and applies the mount step for an imported pool
- **THEN** the listed datasets are mounted at the reviewed mountpoints, and datasets with a locked key or a conflicting directory stay unmounted with the reason

#### Scenario: Busy or foreign pool

- **WHEN** a dataset of the pool is busy, the pool name is already imported, or the pool was last used by another host
- **THEN** export or import is refused, or for another host requires typing the pool name after a warning

### Requirement: Device operations

The explorer SHALL replace, offline, online, attach and detach devices, add VDEVs and expand RAIDZ VDEVs on granted pools, show the effect on redundancy before each, and follow resulting resilvers and expansions as tasks.

#### Scenario: Replace a failed disk

- **WHEN** a mirror member has failed and the operator replaces it with a granted blank disk
- **THEN** a resilver appears as a task and the pool returns to healthy afterwards

#### Scenario: Loss of redundancy

- **WHEN** offline or detach would leave a VDEV without a healthy copy
- **THEN** no plan is issued

#### Scenario: Grow a pool

- **WHEN** the operator attaches a granted disk to a RAIDZ VDEV or adds a VDEV
- **THEN** the preview states that the addition cannot be removed later where that applies, and an expansion appears as a task

#### Scenario: Interrupted work

- **WHEN** the host restarts during a resilver or expansion
- **THEN** the task panel shows the native state after the restart and never reports completion Zino did not observe

### Requirement: Bay of a disk

Within a pool grant, the operator SHALL be able to write down where a disk sits, in one line of up to 40 characters. Zino SHALL keep it in the pool and SHALL show it wherever the disk is named for a replacement. It SHALL say that a person entered it.

#### Scenario: Dead disk

- **WHEN** a disk with a bay fails and its device disappears
- **THEN** the pool page and the review of the replacement show the bay and the last known serial number

#### Scenario: New disk in the same bay

- **WHEN** a replacement ends
- **THEN** the result asks whether the new disk sits in the same bay and does not assume it
