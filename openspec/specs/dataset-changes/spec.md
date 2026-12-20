# dataset-changes Specification

## Purpose

How operators review and apply snapshots and property changes within the helper's dataset grant, and when a plan can no longer be used.

## Requirements

### Requirement: Review and verify each dataset change

The explorer SHALL offer dataset changes only within the running helper's explicit scope. It SHALL show the target and native command, bind a plan to one session for two minutes, apply it at most once and verify the result from a fresh reading.

#### Scenario: No dataset grant

- **WHEN** the helper is missing, does not support dataset writes or does not grant the selected dataset
- **THEN** inventory remains available, no dataset plan can be applied and the page explains the missing access

#### Scenario: Expired, foreign or repeated submission

- **WHEN** a plan is submitted after expiry, from another session or concurrently from two tabs
- **THEN** expired and foreign submissions run nothing and competing valid submissions run at most one command

#### Scenario: Native refusal or uncertain result

- **WHEN** the command fails, the reply is lost or the post-write reading cannot confirm the reviewed change
- **THEN** the explorer reports failure or uncertainty without raw diagnostics, automatic retry or rollback, and shows the observed result where available

### Requirement: Snapshots through a reviewed plan

The explorer SHALL create snapshots of an existing dataset, optionally recursive, through a plan that lists every snapshot to be created and refuses existing names.

#### Scenario: Single snapshot without scripts

- **WHEN** a signed-in operator reviews and applies a non-recursive snapshot on a filesystem or volume with JavaScript disabled
- **THEN** the preview names exactly one snapshot and only that snapshot is created

#### Scenario: Recursive snapshot

- **WHEN** the operator previews and applies a recursive snapshot of `tank/media`
- **THEN** the preview and the result list the same snapshots, which appear in the inventory with their creation time

#### Scenario: Name already taken

- **WHEN** a snapshot with that name exists on any affected dataset
- **THEN** the preview refuses it and nothing runs

#### Scenario: Changed subtree

- **WHEN** a descendant is added, removed, renamed or replaced, or a conflicting snapshot appears after review
- **THEN** applying the stale recursive plan creates no snapshots and requires a fresh review

#### Scenario: Invalid snapshot name or incomplete list

- **WHEN** the submitted component contains a dataset separator, snapshot separator or option prefix, or the complete target list cannot be verified or represented within the request limit
- **THEN** no plan is issued and no partial snapshot operation is attempted

### Requirement: Property changes with inheritance preview

The explorer SHALL preview one property at a time with the current and proposed values and sources, affected descendants and effects on existing data or space. It SHALL support setting and inheriting `compression` on filesystems and volumes and `atime` and `recordsize` on filesystems. It SHALL support setting or clearing `quota` on filesystems and `reservation` on filesystems and volumes.

#### Scenario: Override an inherited value

- **WHEN** the operator sets `compression=zstd` on `tank/media`, which inherits `lz4` from `tank`
- **THEN** the preview shows the change from inherited `lz4` to local `zstd`, the descendants that will inherit it and that only new writes are compressed differently

#### Scenario: Return to inheritance

- **WHEN** the operator chooses to inherit a locally set value
- **THEN** the preview shows the value the dataset will inherit and its source, and applying runs `zfs inherit` for that property only

#### Scenario: Override shields a branch

- **WHEN** one descendant has a local override and another inherits through the selected filesystem
- **THEN** the preview distinguishes the unchanged branch from the affected branch and the command changes only the selected dataset's local property

#### Scenario: Change access time or record size

- **WHEN** the operator previews `atime=off` or a supported `recordsize` on a filesystem
- **THEN** the preview explains the effect on future reads or newly created files respectively, and apply verifies the native value and source

#### Scenario: Set or clear space limits

- **WHEN** an operator sets a quota or reservation or clears it with `none`
- **THEN** the preview distinguishes a hard limit from guaranteed space, describes the impact on descendants or ancestor capacity, and never offers inheritance for either property

#### Scenario: Clear a local limit

- **WHEN** a quota or reservation is cleared with `none`
- **THEN** the preview and verified result distinguish the resulting local zero from a default zero

#### Scenario: Inheritance changed after preview

- **WHEN** an ancestor value, relevant source or affected descendant changes after review, even if the displayed effective value stays the same
- **THEN** the plan is refused without writing and the operator must review the new state

#### Scenario: Unsupported property or value

- **WHEN** a request names a property outside the allowlist, a value the property does not accept, a property invalid for the dataset type, an unsupported feature or an unverifiable inheritance source
- **THEN** it is refused before a plan exists
