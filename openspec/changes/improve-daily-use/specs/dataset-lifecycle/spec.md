## ADDED Requirements

### Requirement: A path as the operator has it

The form to restore a file SHALL accept the path from the top of the dataset and the full path below its mountpoint. It SHALL propose a new name with the day of the snapshot. Every refusal SHALL return to the filled form, also without JavaScript. The helper SHALL decide about the paths with the same checks in every case.

#### Scenario: Path from a file manager

- **WHEN** the operator enters `/srv/media/a/taxes.ods` for a snapshot of 18 December of the filesystem mounted at `/srv/media`
- **THEN** the review names `a/taxes (18 Dec).ods` as the target

#### Scenario: Path that leads nowhere

- **WHEN** the path is outside the mountpoint, or the snapshot has no file there
- **THEN** the form says which of these it is and keeps what was entered

### Requirement: What a rollback leaves alone

The review of a rollback SHALL name the datasets below that keep their state, and SHALL point to a clone or a restored file as the ways that discard nothing.

#### Scenario: Dataset with children

- **WHEN** the operator reviews a rollback of `tank/media`, which has the child `tank/media/photos`
- **THEN** the review says that `tank/media/photos` is not rolled back
