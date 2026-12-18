## ADDED Requirements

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
