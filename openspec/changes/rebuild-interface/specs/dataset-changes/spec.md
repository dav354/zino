## MODIFIED Requirements

### Requirement: Property changes with inheritance preview

The explorer SHALL preview one or several property changes of one dataset together, each with the current and proposed values and sources, affected descendants and effects on existing data or space. It SHALL support setting and inheriting `compression` on filesystems and volumes and `atime` and `recordsize` on filesystems. It SHALL support setting or clearing `quota` on filesystems and `reservation` on filesystems and volumes.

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

#### Scenario: Several changes in one review

- **WHEN** the operator chooses values for `atime`, `compression` and `recordsize` of one dataset and submits the form once
- **THEN** one review names every change with its own command in the order it will run, leaves out values already in effect, and one Apply runs them one after another

#### Scenario: Failure among several changes

- **WHEN** the second of three commands fails
- **THEN** the third never runs, and the result names what changed, what failed and what was not tried

#### Scenario: Refused value keeps the form

- **WHEN** one of several entered values is refused
- **THEN** the form returns with the reason, which names the property, and keeps every entry
