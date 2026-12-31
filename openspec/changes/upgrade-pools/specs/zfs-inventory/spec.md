## ADDED Requirements

### Requirement: Missing features

The pool page SHALL name the features that the installed OpenZFS supports and the pool does not have enabled, and SHALL leave out those that `compatibility` excludes.

#### Scenario: Limited pool

- **WHEN** a pool has `compatibility=openzfs-2.1-linux`
- **THEN** later features do not count as missing
