## ADDED Requirements

### Requirement: Dependencies of datasets and snapshots

The explorer SHALL show a dataset's origin and clones, snapshot holds, space used by snapshots, and for encrypted datasets the encryption root and key status, without a helper.

#### Scenario: Clone and hold created over SSH

- **WHEN** a clone and a hold are created over SSH and the operator refreshes
- **THEN** the clone shows its origin, the snapshot lists the clone and the hold, and a destroy preview names both as blockers

#### Scenario: Unreadable dependency

- **WHEN** a dependency reading fails
- **THEN** the page reports it as unavailable and destructive previews for that dataset are refused rather than assuming no dependents
