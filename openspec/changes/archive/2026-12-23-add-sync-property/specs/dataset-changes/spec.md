## ADDED Requirements

### Requirement: Synchronous writes

The explorer SHALL show `sync` and support setting it to `standard`, `always` or `disabled` and inheriting it, on filesystems and volumes. It SHALL warn whenever a reviewed change leads to `disabled`.

#### Scenario: Disable synchronous writes

- **WHEN** the operator reviews `sync=disabled` for a dataset, alone, with other changes or in a creation
- **THEN** the review warns that a crash can lose writes that programs were told are safe, and Apply runs the reviewed command

#### Scenario: Inherit a disabled value

- **WHEN** the operator returns `sync` to inheritance and an ancestor has `disabled`
- **THEN** the review shows the same warning

#### Scenario: Other value

- **WHEN** the operator reviews `standard` or `always`
- **THEN** the review shows the change without a warning, and any other value is refused before a plan exists
