## ADDED Requirements

### Requirement: Readable appearance and density

The explorer SHALL support light, dark and system appearance and compact and comfortable spacing through keyboard-accessible controls without changing inventory, access or task behavior.

#### Scenario: System and explicit appearance

- **WHEN** the operating system switches appearance and the operator then chooses a fixed theme
- **THEN** System follows the operating system and the explicit choice survives another system change and navigation in that tab

#### Scenario: Change density during a scrub

- **WHEN** the operator changes spacing on a dataset page
- **THEN** table spacing changes without losing the selection, panel size, scrub identity or live updates

#### Scenario: Health and focus remain readable

- **WHEN** an operator uses the keyboard at 200 percent zoom in each light and dark density combination
- **THEN** focus remains visible, controls are reachable, and degraded, denied and stale states are readable without relying on color alone

#### Scenario: Defaults and isolation

- **WHEN** scripts are disabled, storage is blocked or saved choices are invalid
- **THEN** the default presentation remains usable, no external assets load and the demo stays marked and read-only
