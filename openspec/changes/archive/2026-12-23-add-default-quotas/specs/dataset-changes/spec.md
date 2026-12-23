## ADDED Requirements

### Requirement: Default quotas

The explorer SHALL show and set `defaultuserquota` and `defaultgroupquota` on filesystems if the installed OpenZFS supports them, and SHALL clear them with `none`.

#### Scenario: Limit every user

- **WHEN** the operator sets a default user quota on a filesystem
- **THEN** the review says that users with a quota of their own and child datasets are not affected, and Apply runs the reviewed command

#### Scenario: Older OpenZFS

- **WHEN** the installed OpenZFS does not know these properties
- **THEN** the page does not offer them, everything else works, and a direct request is refused with the version it needs
