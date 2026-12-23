## ADDED Requirements

### Requirement: Storage workspace

The explorer SHALL use the available window for a resource tree, resource tabs, a contextual toolbar and the task panel, and SHALL give every resource tab its own URL.

#### Scenario: Move between resources

- **WHEN** the operator opens the Snapshots tab of a dataset, selects another dataset and uses the browser's Back button
- **THEN** the earlier dataset and tab return, and the tree and task panel keep their state

#### Scenario: Unavailable action

- **WHEN** an action is not possible because of the grant, read-only mode or the resource's state
- **THEN** the toolbar still shows it as unavailable with the reason

### Requirement: Actions in dialogs

The explorer SHALL open forms, reviews and results in a dialog when scripts are available and SHALL offer the same workflow as pages without scripts.

#### Scenario: Create a dataset in a dialog

- **WHEN** the operator creates a dataset from the toolbar
- **THEN** form, review and result appear in one dialog, and closing it returns focus to the button and shows the new dataset

#### Scenario: Session expires in a dialog

- **WHEN** the session expires before Apply
- **THEN** nothing runs and the dialog asks the operator to sign in again

#### Scenario: Workflow without scripts

- **WHEN** scripts are unavailable
- **THEN** the same action completes through full pages with the same checks and confirmation

### Requirement: Values with units

Forms SHALL accept sizes in bytes or with a binary unit, SHALL offer fixed value sets as lists and SHALL show the exact bytes in the review.

#### Scenario: Quota with a unit

- **WHEN** the operator enters `1.5T` as quota
- **THEN** the review shows 1649267441664 bytes and the native command that sets them

#### Scenario: Invalid size

- **WHEN** a value is no size, not whole bytes or outside the property's limits
- **THEN** nothing is planned and the form keeps the value next to the reason

### Requirement: Sortable tables

The explorer SHALL let the operator sort inventory and task tables by column with pointer and keyboard and SHALL compare sizes and times by value.

#### Scenario: Sort by size

- **WHEN** the operator sorts datasets of 900 MiB, 2 GiB and 1 TiB by size
- **THEN** they are ordered by bytes, and activating the heading again reverses and then restores the order

### Requirement: Context menu

The explorer SHALL offer a context menu in the tree by pointer and keyboard, and every entry SHALL also exist as a visible control or documented key.

#### Scenario: Fold a subtree

- **WHEN** the operator chooses Collapse all below on a dataset
- **THEN** its descendants fold and stay folded after navigation in that tab

### Requirement: Readable appearance

The explorer SHALL support light, dark and system appearance on a settings page through keyboard-accessible controls without changing inventory, access or task behavior. It SHALL use one compact spacing. In these appearances, text and status colors SHALL reach a contrast of 4.5:1 and focus indicators 3:1 against the page background.

#### Scenario: System and explicit appearance

- **WHEN** the operating system switches appearance and the operator then chooses a fixed theme
- **THEN** System follows the operating system and the explicit choice survives another system change and navigation in that tab

#### Scenario: Health and focus remain readable

- **WHEN** an operator uses the keyboard at 200 percent zoom in the light and dark appearance
- **THEN** focus remains visible, controls are reachable, and degraded, denied and stale states are readable without relying on color alone

#### Scenario: Defaults and isolation

- **WHEN** scripts are disabled, storage is blocked or saved choices are invalid
- **THEN** the default presentation remains usable, no external assets load and the demo stays marked and isolated from the host

## MODIFIED Requirements

### Requirement: Visible source and freshness

The explorer SHALL identify demo data persistently and distinguish a successful empty result, current observation, partial failure and stale data.

#### Scenario: Demo navigation

- **WHEN** the user navigates from the synthetic dashboard to a pool and then a dataset
- **THEN** each view identifies itself as demo data and offers no change that could reach a host

#### Scenario: Simulated change

- **WHEN** the user reviews and applies a dataset change in the demo
- **THEN** only the synthetic data in memory changes, and review and result say that no host command ran

#### Scenario: Refresh failure

- **WHEN** a refresh fails after a valid reading
- **THEN** any retained reading is labeled stale with its observation time and an actionable sanitized error

#### Scenario: Host with no pools

- **WHEN** a live host successfully reports zero imported pools
- **THEN** the dashboard shows a valid empty state without offering to create a pool or substituting demo data

### Requirement: Inline maintenance history

The task list SHALL load journal entries below the tasks only when the operator asks for them, without leaving the selected resource. It SHALL keep live task updates independent of that reading and retain the full-page fallback.

#### Scenario: Check history while inspecting a dataset

- **WHEN** the operator chooses to show earlier events on a dataset page
- **THEN** the dataset and URL stay selected and one request adds the same entries as the full page, newest first, with time, source, unit or pool, and message rendered as text

#### Scenario: No automatic journal reads

- **WHEN** the operator folds and unfolds the panel, navigates or reloads the page
- **THEN** no journal request runs until the operator asks again

#### Scenario: Updates while tasks are out of view

- **WHEN** a scrub changes state while the panel is folded or scrolled to earlier events
- **THEN** its row shows the latest state once and the events stay, without a second event stream or keepalive timer

#### Scenario: Session expires before opening History

- **WHEN** the request for earlier events returns HTTP 401
- **THEN** the panel prompts the operator to sign in again and shows no entries

#### Scenario: Late history response

- **WHEN** the operator asks again before an earlier request finishes
- **THEN** only the latest request can fill the list

#### Scenario: Demo history

- **WHEN** the operator shows earlier events in the demo
- **THEN** the demo remains labeled, shows only synthetic entries and sends no keepalives

#### Scenario: History is empty or unavailable

- **WHEN** history returns no entries, access is denied, the session ended or a read fails
- **THEN** the list says which of these happened, shows no old entries as current and leaves task progress available

#### Scenario: History without scripts

- **WHEN** JavaScript is disabled
- **THEN** the panel shows the server-rendered tasks and a working link to the full History page without unusable script controls

## REMOVED Requirements

### Requirement: Readable appearance and density

**Reason**: One compact spacing replaces the choice between two densities.

**Migration**: The new requirement "Readable appearance" keeps the themes and contrast targets. A saved density is ignored.
