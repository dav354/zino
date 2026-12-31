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

### Requirement: Setup in the terminal

`zino setup` SHALL show the difference of every file and SHALL write only after a confirmation.

#### Scenario: Changed by hand

- **WHEN** `/etc/default/zino` has a comment and an option that the setup does not ask for
- **THEN** both stay

#### Scenario: Stopped halfway

- **WHEN** the operator ends the setup before the confirmation
- **THEN** no file changed

#### Scenario: No terminal

- **WHEN** it runs without a terminal
- **THEN** it ends with an explanation and changes nothing

#### Scenario: Second run

- **WHEN** it runs again with the same answers
- **THEN** it says that nothing changes

### Requirement: Configurator

The configurator SHALL print a configuration that the released version accepts, SHALL send none of the entries, and SHALL print a placeholder for each secret.

#### Scenario: Printed file

- **WHEN** the printed files are used on a host
- **THEN** Zino starts with exactly the chosen options

#### Scenario: Offline

- **WHEN** the network is cut after the page has loaded
- **THEN** it keeps working

#### Scenario: Older release

- **WHEN** the operator chooses an older version
- **THEN** options that came later are missing
