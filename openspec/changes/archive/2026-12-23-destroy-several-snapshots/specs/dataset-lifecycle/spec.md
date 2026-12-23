## ADDED Requirements

### Requirement: Destroy several snapshots together

The explorer SHALL destroy a selection of snapshots of one dataset with one reviewed command after the operator types the name of the dataset, and SHALL show the native estimate of the space the selection frees together.

#### Scenario: Shared blocks

- **WHEN** two snapshots hold the same deleted file and the operator selects both
- **THEN** the review lists both and the space of the file, and Apply removes exactly these two

#### Scenario: Selected snapshot is gone

- **WHEN** one of the selected snapshots no longer exists at review or Apply
- **THEN** the selection is refused and no snapshot is destroyed

#### Scenario: Held or cloned snapshot

- **WHEN** a selected snapshot has a hold or a dependent clone
- **THEN** the review names it and issues no plan
