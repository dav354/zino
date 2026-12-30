## ADDED Requirements

### Requirement: Missing pools

The dashboard SHALL name every pool that was imported before and is not now, with the time it was last seen. It SHALL NOT claim to know why. Zino SHALL look at its start, with every page that reads the pools and once an hour.

#### Scenario: One of three pools after a restart

- **WHEN** the host starts and imports two of its three pools
- **THEN** the dashboard names the third as not imported, before every other problem, with the time it was last seen and the command that lists importable pools

#### Scenario: Pools could not be read

- **WHEN** the reading of the pools fails
- **THEN** no pool is called missing, and the page reports the failed reading

#### Scenario: Pool returns

- **WHEN** the pool is imported again, also under another name
- **THEN** the line is gone on the next page

#### Scenario: New GUID

- **WHEN** `zpool reguid` changes the GUID of a pool whose name and members stay
- **THEN** it counts as the same pool

#### Scenario: Another pool with the name

- **WHEN** a pool is created with the name of a missing one, from other disks
- **THEN** the former pool stays missing, and the line says that the name now belongs to another pool

### Requirement: Pools that come and go

An administrator SHALL be able to mark a missing pool as not always here, or to forget it. Neither SHALL change anything but the memory of Zino. A forgotten pool SHALL count as new when it is imported again.

#### Scenario: Backup on USB

- **WHEN** the operator marks a missing pool as not always here, then imports and exports it again
- **THEN** no warning appears

#### Scenario: Not hidden

- **WHEN** a pool marked as not always here is absent
- **THEN** the dashboard names it below the pools without a warning, and the operator can turn the warning on again

#### Scenario: Viewer

- **WHEN** a person who may only look sends the request
- **THEN** it is refused and the warning stays

### Requirement: Muted warnings

An administrator SHALL be able to mute one line of the list for 1, 7, 30 or 90 days, with an optional reason. The dashboard SHALL say how many are muted and show each with its end, reason and who muted it. A muted line SHALL NOT hide another problem of the same thing.

#### Scenario: Worse than before

- **WHEN** the SMART findings of a disk are muted and its pool becomes degraded
- **THEN** the list shows the degraded pool

#### Scenario: Time is up

- **WHEN** the end passes and the problem is still there
- **THEN** the line is back in the list

#### Scenario: Solved meanwhile

- **WHEN** the problem goes away and appears again before the end
- **THEN** the line is back in the list, because it is a new problem

### Requirement: Memory without authority

No plan, grant or change SHALL depend on what Zino remembers. A missing, damaged or foreign file SHALL cost only the memory. A run by hand SHALL write no file.

#### Scenario: Damaged file

- **WHEN** the file cannot be read at the start
- **THEN** Zino starts with an empty memory, says so in the journal and replaces the file with the next save

#### Scenario: Idle disks

- **WHEN** Zino looks without an open page
- **THEN** no disk of an idle pool is read or written

#### Scenario: Full disk

- **WHEN** the file cannot be saved
- **THEN** the former file stays, the pages work and the journal has the reason
