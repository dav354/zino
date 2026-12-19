# explorer-ui Specification

## Purpose

How the browser and the versioned read API present the same observations, their source and their freshness.

## Requirements

### Requirement: Consistent browser and API inventory

The explorer SHALL provide a versioned read API, dashboard, navigable storage tree and resource details backed by the same authorized observations and explicit units.

#### Scenario: Healthy pool summary

- **WHEN** an authorized user opens the dashboard with one healthy imported pool in the Debian guest
- **THEN** the browser and read API agree with the guest on pool name, health, total size, allocated space and free space after unit conversion

#### Scenario: Partial inventory

- **WHEN** an authorized client requests the inventory and one query is denied, unsupported or malformed
- **THEN** that section reports a sanitized error code, every other section keeps its data, and the response fails only if both the pool and dataset listings are unavailable

#### Scenario: Inspect a dataset

- **WHEN** the user selects a nested filesystem beneath a pool
- **THEN** the tree retains its context and the detail view agrees with the corresponding API identity, space values and property sources

#### Scenario: Selection disappears

- **WHEN** an external change removes the selected resource before refresh
- **THEN** the interface explains that the target disappeared instead of silently substituting another resource

### Requirement: Visible source and freshness

The explorer SHALL identify demo data persistently and distinguish a successful empty result, current observation, partial failure and stale data.

#### Scenario: Demo navigation

- **WHEN** the user navigates from the synthetic dashboard to a pool and then a dataset
- **THEN** each view identifies itself as demo data and exposes no storage write controls

#### Scenario: Refresh failure

- **WHEN** a refresh fails after a valid reading
- **THEN** any retained reading is labeled stale with its observation time and an actionable sanitized error

#### Scenario: Host with no pools

- **WHEN** a live host successfully reports zero imported pools
- **THEN** the dashboard shows a valid empty state without offering to create a pool or substituting demo data

### Requirement: Task panel

Every page SHALL show a task panel with start time, origin, actor, target, kind, progress and state, rendered from the shared snapshot and updated live when scripts are available.

#### Scenario: Navigation keeps the panel

- **WHEN** the user moves from the dashboard to a pool and a dataset during a scrub
- **THEN** each page shows the same task with current progress

#### Scenario: Without JavaScript

- **WHEN** a browser does not run scripts
- **THEN** the panel shows the tasks as of page load and the inventory works as before

#### Scenario: Unknown values

- **WHEN** the actor, rate or remaining time is not known
- **THEN** the panel shows it as unknown instead of a guess or zero

#### Scenario: Demo task

- **WHEN** the user opens the demo
- **THEN** the panel shows a synthetic running scrub marked as demo data
