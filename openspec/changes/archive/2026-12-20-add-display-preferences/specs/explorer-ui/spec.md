## ADDED Requirements

### Requirement: Readable appearance and density

The explorer SHALL support light, dark and system appearance and compact and comfortable spacing through keyboard-accessible controls without changing inventory, access or task behavior. In these appearances, text and status colors SHALL reach a contrast of 4.5:1 and focus indicators 3:1 against the page background.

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

### Requirement: Built-in palettes

The same control SHALL offer Nord, Dracula, Gruvbox Dark and Light, Rosé Pine and Dawn, GitHub Dark and Light, Catppuccin Mocha and Latte, Solarized Dark and Light, Tokyo Night and One Dark with their original colors. Each palette's main text SHALL reach 4.5:1; states SHALL stay recognizable from their text, not color alone.

#### Scenario: Named palette

- **WHEN** the operator selects each built-in palette in turn
- **THEN** the page uses that palette's original background and roles, its main text meets 4.5:1, and the choice survives navigation in that tab
