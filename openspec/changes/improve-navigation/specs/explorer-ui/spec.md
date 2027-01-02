## ADDED Requirements

### Requirement: Reclaim the tree width

The operator SHALL be able to hide the desktop tree and restore its width and branches. The choice SHALL survive navigation in that browser tab when tab storage is available.

#### Scenario: Room for a table

- **WHEN** the operator hides the resized tree, navigates and reloads
- **THEN** the tree stays hidden, the content gets its space and showing it restores the chosen width

#### Scenario: Compact window

- **WHEN** a window with a hidden desktop tree becomes narrow
- **THEN** Storage still opens and returning to desktop restores the earlier choice

### Requirement: Navigate a storage path

The explorer SHALL offer keyboard-accessible sibling links for the selected dataset and its ancestors, even with the tree hidden. Filtering SHALL NOT change saved folds.

#### Scenario: Change branches

- **WHEN** the operator browses a path level using the keyboard
- **THEN** Escape returns focus to the opener and choosing a sibling opens that resource at its own URL

#### Scenario: Find a folded descendant

- **WHEN** the operator filters for an entry in a folded branch
- **THEN** the entry and its parents appear, only matches count and clearing the filter restores the fold

### Requirement: Find resources on this host

The explorer SHALL offer search from the header and with `/` outside editing controls and dialogs. It SHALL search only resources available through the signed-in workspace and distinguish a failed listing from no matches.

#### Scenario: Jump with the tree hidden

- **WHEN** the operator searches by storage path or disk name with the tree hidden
- **THEN** the result leads to the existing resource URL and Escape cancels without navigation

#### Scenario: Look beyond storage

- **WHEN** the operator explicitly includes other listings
- **THEN** only available listing pages are read, matching rows can be opened and a failed page is named

### Requirement: Follow existing relationships

The explorer SHALL link listed people to their listed groups and back, and connect dataset sharing and schedules with their host listings without requiring scripts.

#### Scenario: Follow a membership

- **WHEN** the operator follows a listed group from an account and the member link back
- **THEN** each link targets the corresponding row without starting a change

#### Scenario: Check a dataset in context

- **WHEN** the operator follows a known dataset from a share or snapshot schedule
- **THEN** the relevant dataset tab links back to the host listing and missing targets do not gain speculative links
