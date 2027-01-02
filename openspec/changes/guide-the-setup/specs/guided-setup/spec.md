## ADDED Requirements

### Requirement: First visit

The dashboard SHALL list what the host still lacks for safe operation, derived from its state, with a link to the form for each entry. The list SHALL be dismissible for each person.

#### Scenario: Existing server

- **WHEN** scrubs already run by a timer that someone else set up
- **THEN** the list shows scrubs as done

#### Scenario: Dismissed

- **WHEN** an operator dismisses the list
- **THEN** it stays away until they ask for it in the settings

#### Scenario: Viewer

- **WHEN** a viewer opens the dashboard
- **THEN** the list is not shown
