## ADDED Requirements

### Requirement: Adjustable task panel

With JavaScript, the explorer SHALL let the operator collapse, expand and resize the bottom panel by keyboard and pointer. It SHALL retain the expanded height and collapse state across page loads in the current browser tab when tab storage is available.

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
- **THEN** the panel opens with safe defaults and resizing, switching views and live task updates still work

### Requirement: Inline maintenance history

The explorer SHALL offer the existing maintenance history on demand in the panel without leaving the selected resource. It SHALL keep live task updates independent of the history snapshot and retain the full-page fallback.

#### Scenario: Check history while inspecting a dataset

- **WHEN** the operator opens History from the panel on a dataset page
- **THEN** the dataset and URL stay selected and one request shows the same entries as the full page for that reading, newest first, with time, source, unit or pool, and message rendered as text

#### Scenario: No automatic journal reads

- **WHEN** the operator leaves History open, collapses and expands the panel, then navigates to another pool or reloads the inventory page
- **THEN** no further inline history request runs until the operator explicitly selects History again and the new page starts on Tasks

#### Scenario: Updates while tasks are out of view

- **WHEN** a scrub changes state while History is selected or the panel is collapsed
- **THEN** returning to Tasks shows the latest state of that scrub once, without starting a second event stream or keepalive timer

#### Scenario: History is empty or unavailable

- **WHEN** history returns no entries, access is denied or a read fails
- **THEN** the panel distinguishes an empty result from denied access and other failures, shows no old entries as current and leaves task progress available

#### Scenario: Session expires before opening History

- **WHEN** the inline history request returns HTTP 401
- **THEN** the panel prompts the operator to sign in again and shows no history entries

#### Scenario: Late history response

- **WHEN** the operator switches back to Tasks and reopens History before an earlier request finishes
- **THEN** only the latest request can populate the history view and no response changes the selected view

#### Scenario: Demo history

- **WHEN** the operator opens History in the demo panel
- **THEN** the demo remains labeled, shows only synthetic entries and sends no keepalives

#### Scenario: History without scripts

- **WHEN** JavaScript is disabled
- **THEN** the panel shows the server-rendered task snapshot and a working link to the full History page without unusable script controls
