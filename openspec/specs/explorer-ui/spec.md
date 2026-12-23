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

#### Scenario: One unreadable pool

- **WHEN** native status is valid but one pool in it is malformed or inconsistent
- **THEN** that pool shows its own sanitized error, is not presented as healthy and gets no maintenance plan, while every other pool keeps its topology and tasks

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

### Requirement: Dashboard metrics

The dashboard SHALL identify current ARC, CPU, pressure, network and disk readings with units, freshness and source. Other pages SHALL NOT subscribe to metrics.

#### Scenario: Current and missing values

- **WHEN** a dashboard receives a partial sample
- **THEN** available values show units and sample time, unavailable measurements are distinguished from zero and demo readings remain labeled

#### Scenario: Interrupted metrics connection

- **WHEN** the metrics stream disconnects while task updates continue
- **THEN** retained measurements are marked stale until a new sample arrives and neither the task state nor its connection status changes as a result

#### Scenario: Dashboard without scripting

- **WHEN** the operator opens the dashboard with scripts disabled
- **THEN** the page explains that live metrics need scripting, keeps inventory accessible and requests no metrics stream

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

### Requirement: Checkpoints and data errors stand out

The explorer SHALL name a pool checkpoint and data errors on the page of the pool and among the problems of the dashboard.

#### Scenario: Existing checkpoint

- **WHEN** a pool has a checkpoint
- **THEN** both pages say since when it exists, how much space it holds and that it blocks changes to the devices

#### Scenario: Healthy pool with damaged files

- **WHEN** a pool is `ONLINE` and lists data errors
- **THEN** the dashboard names the pool as a problem
