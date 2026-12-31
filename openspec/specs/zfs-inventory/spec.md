# zfs-inventory Specification

## Purpose

How the explorer reads pools, VDEVs, datasets and property sources from native OpenZFS state without changing it.

## Requirements

### Requirement: Observe imported pools

The explorer SHALL report native pool identity, health, capacity and VDEV topology without adopting, importing or modifying storage.

#### Scenario: Degraded mirror

- **WHEN** native status identifies a degraded pool with a faulted mirror member
- **THEN** the inventory preserves the pool GUID, hierarchy, member state and available space measurements without presenting the pool as healthy

#### Scenario: Discovery error

- **WHEN** a required listing fails, times out or returns invalid data
- **THEN** the affected inventory reports an error instead of a successful empty listing or zero capacity

### Requirement: Dataset identity and property origin

The explorer SHALL distinguish nested filesystems and volumes, retain their full names and display supported property values with their observed sources.

#### Scenario: Inherited and local properties

- **WHEN** `tank/media` inherits compression from `tank` and has a local quota
- **THEN** the compression source identifies the ancestor and the quota source is local without inventing an actor

#### Scenario: A volume and an unavailable mount

- **WHEN** an inventory contains a zvol and an unmounted filesystem
- **THEN** the volume shows its type and volume information and the filesystem is not shown as mounted

#### Scenario: External change

- **WHEN** an administrator changes a property through SSH and the next refresh succeeds
- **THEN** the new value and origin appear without import, synchronization or write-back

### Requirement: Native snapshot inventory

The explorer SHALL show snapshots of the selected filesystem or volume, the newest first, with their names and native creation times, independently of write access.

#### Scenario: Snapshot created outside the explorer

- **WHEN** a snapshot is created over SSH and the operator refreshes the dataset page in read-only mode
- **THEN** its full name and creation time match the native reading, without contacting a helper

#### Scenario: Empty or failed snapshot reading

- **WHEN** the selected dataset has no snapshots or its snapshot listing fails
- **THEN** the page distinguishes a successful empty result from an unavailable listing and keeps independently readable dataset details visible

### Requirement: Dependencies of datasets and snapshots

The explorer SHALL show a dataset's origin and clones, snapshot holds, space used by snapshots, and for encrypted datasets the encryption root and key status, without a helper.

#### Scenario: Clone and hold created over SSH

- **WHEN** a clone and a hold are created over SSH and the operator refreshes
- **THEN** the clone shows its origin, the snapshot lists the clone and the hold, and a destroy preview names both as blockers

#### Scenario: Unreadable dependency

- **WHEN** a dependency reading fails
- **THEN** the page reports it as unavailable and destructive previews for that dataset are refused rather than assuming no dependents

### Requirement: Missing features

The pool page SHALL name the features that the installed OpenZFS supports and the pool does not have enabled, and SHALL leave out those that `compatibility` excludes.

#### Scenario: Limited pool

- **WHEN** a pool has `compatibility=openzfs-2.1-linux`
- **THEN** later features do not count as missing
