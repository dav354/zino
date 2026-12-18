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
