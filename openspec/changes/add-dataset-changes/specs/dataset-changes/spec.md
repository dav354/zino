## ADDED Requirements

### Requirement: Snapshots through a reviewed plan

The explorer SHALL create snapshots of an existing dataset, optionally recursive, through a plan that lists every snapshot to be created and refuses existing names.

#### Scenario: Recursive snapshot

- **WHEN** the operator previews and applies a recursive snapshot of `tank/media`
- **THEN** the preview and the result list the same snapshots, which appear in the inventory with their creation time

#### Scenario: Name already taken

- **WHEN** a snapshot with that name exists on any affected dataset
- **THEN** the preview refuses it and nothing runs

### Requirement: Property changes with inheritance preview

The explorer SHALL set or inherit allowlisted properties through a plan that shows current value and source, the new value, affected descendants and whether existing data changes.

#### Scenario: Override an inherited value

- **WHEN** the operator sets `compression=zstd` on `tank/media`, which inherits `lz4` from `tank`
- **THEN** the preview shows the change from inherited `lz4` to local `zstd`, the descendants that will inherit it and that only new writes are compressed differently

#### Scenario: Return to inheritance

- **WHEN** the operator chooses to inherit a locally set value
- **THEN** the preview shows the value the dataset will inherit and its source, and applying runs `zfs inherit` for that property only

#### Scenario: Unsupported property or value

- **WHEN** a request names a property outside the allowlist or a value the property does not accept
- **THEN** it is refused before a plan exists
