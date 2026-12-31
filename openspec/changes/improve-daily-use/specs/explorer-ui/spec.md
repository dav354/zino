## ADDED Requirements

### Requirement: Needs attention

The dashboard SHALL start with one list of what needs attention: pools, disks with SMART findings, shares that are not mounted or whose dataset is gone, schedules that failed or are late, and parameters that wait for a restart. Each line SHALL name the thing, its consequence and a link. It SHALL say what could not be read, SHALL NOT delay the page for a slow source, and SHALL be absent when nothing is to report.

#### Scenario: A disk with findings and a degraded pool

- **WHEN** a pool is degraded and a disk of another one has SMART findings
- **THEN** the list has a line for each with a link to its page, also when the disk answers only after the page

#### Scenario: A source fails

- **WHEN** the shares or the schedules cannot be read
- **THEN** the list says so and still shows what is known about everything else

#### Scenario: Nothing to report

- **WHEN** every source is read and nothing needs attention
- **THEN** the dashboard has neither the list nor its heading

### Requirement: Keyboard keeps its place

The explorer SHALL offer links past the tree to the content and to the pages of the host. Escape SHALL close an open menu. When a menu or a dialog closes, the focus SHALL return to what opened it.

#### Scenario: Cancel a review from the menu

- **WHEN** the operator opens **Destroy** in the menu **More** and leaves the dialog with Escape
- **THEN** the menu is closed and its button has the focus

## MODIFIED Requirements

### Requirement: Adjustable task panel

With JavaScript, the explorer SHALL let the operator collapse, expand and resize the bottom panel by keyboard and pointer. It SHALL retain the expanded height and collapse state across page loads in the current browser tab when tab storage is available. Until the operator chooses, the panel SHALL be collapsed in a window that is narrow or low, as at 200 percent zoom.

#### Scenario: Make room for inventory

- **WHEN** the operator adjusts the panel by dragging its upper edge or using the focused resize handle's arrow keys
- **THEN** the panel changes height, the controls stay reachable and the inventory remains accessible even when the viewport shrinks

#### Scenario: Collapse and restore

- **WHEN** the operator collapses the panel, navigates from a pool to a dataset and reloads the page
- **THEN** the panel stays collapsed with the task stream status visible, and expanding it restores the chosen height within the available space

#### Scenario: Tab-local layout

- **WHEN** the operator resizes the panel in one of two open tabs and reloads both
- **THEN** only the resized tab uses the new height and neither tab stores task rows, history entries or account details as preferences

#### Scenario: Unusable preferences

- **WHEN** tab storage is unavailable or contains invalid layout values
- **THEN** the panel opens with safe defaults and resizing and live task updates still work

#### Scenario: Small window

- **WHEN** the operator opens a page on a phone or at 200 percent zoom for the first time
- **THEN** the panel shows only its bar, and without scripts it stands below the page and covers nothing

### Requirement: Built-in palettes

The theme control SHALL also offer Nord, Dracula, Gruvbox Dark and Light, Rosé Pine and Dawn, GitHub Dark and Light, Catppuccin Mocha and Latte, Solarized Dark and Light, Tokyo Night and One Dark with their original colors. Each palette's main text SHALL reach 4.5:1; states SHALL stay recognizable from their text, not color alone.

#### Scenario: Named palette

- **WHEN** the operator selects each built-in palette in turn
- **THEN** the page uses that palette's original background and roles, its main text meets 4.5:1, and the choice survives navigation and new tabs of that browser

### Requirement: Readable appearance

The explorer SHALL support light, dark and system appearance on a settings page through keyboard-accessible controls without changing inventory, access or task behavior. It SHALL use one compact spacing. In these appearances, text and status colors SHALL reach a contrast of 4.5:1 and focus indicators 3:1 against the page background.

#### Scenario: System and explicit appearance

- **WHEN** the operating system switches appearance and the operator then chooses a fixed theme
- **THEN** System follows the operating system and the explicit choice survives another system change, navigation and new tabs of that browser

#### Scenario: Health and focus remain readable

- **WHEN** an operator uses the keyboard at 200 percent zoom in the light and dark appearance
- **THEN** focus remains visible, controls are reachable, and degraded, denied and stale states are readable without relying on color alone

#### Scenario: Defaults and isolation

- **WHEN** scripts are disabled, storage is blocked or saved choices are invalid
- **THEN** the default presentation remains usable and no external assets load
