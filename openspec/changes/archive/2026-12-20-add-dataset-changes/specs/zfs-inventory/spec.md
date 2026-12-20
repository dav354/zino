## ADDED Requirements

### Requirement: Native snapshot inventory

The explorer SHALL show snapshots of the selected filesystem or volume with their full names and native creation times, independently of write access.

#### Scenario: Snapshot created outside the explorer

- **WHEN** a snapshot is created over SSH and the operator refreshes the dataset page in read-only mode
- **THEN** its full name and creation time match the native reading, without contacting a helper

#### Scenario: Empty or failed snapshot reading

- **WHEN** the selected dataset has no snapshots or its snapshot listing fails
- **THEN** the page distinguishes a successful empty result from an unavailable listing and keeps independently readable dataset details visible
