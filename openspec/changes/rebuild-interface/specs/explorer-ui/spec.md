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

### Requirement: Standard and Advanced detail

The explorer SHALL offer a Standard and an Advanced view that change only presentation, never authorization, warnings or confirmation.

#### Scenario: Switch to Advanced

- **WHEN** the operator switches a creation form to Advanced
- **THEN** further properties and the native command appear, and values already entered stay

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
- **THEN** the default presentation remains usable, no external assets load and the demo stays marked and isolated from the host
