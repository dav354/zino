## ADDED Requirements

### Requirement: Shares follow their dataset

Zino SHALL bring back native shares of a filesystem that it unlocks and keep managed shares from pointing nowhere.

#### Scenario: Unlock a shared filesystem

- **WHEN** the operator unlocks a filesystem with `sharenfs` set
- **THEN** the review lists `zfs share`, and the export is active afterwards

#### Scenario: Destroy a shared filesystem

- **WHEN** a filesystem or one of its descendants has a managed share
- **THEN** the review refuses to destroy it and links to the share
