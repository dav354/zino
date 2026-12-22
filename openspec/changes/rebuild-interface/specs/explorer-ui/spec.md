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
