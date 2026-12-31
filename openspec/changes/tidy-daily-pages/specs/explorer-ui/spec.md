## ADDED Requirements

### Requirement: Attention on every page

The bar of the task panel SHALL say on every page, also when folded, how many errors and warnings the dashboard lists, on the color of the worse one and with a link to the list. It SHALL say nothing if the list is empty. No page SHALL wait for the count, and all open pages SHALL share one.

#### Scenario: Errors and warnings

- **WHEN** the dashboard lists two errors and three warnings
- **THEN** the bar of every page says so on the color of an error, readable in every palette

#### Scenario: Missing pool and muted warning

- **WHEN** a pool is missing and another warning is muted
- **THEN** the bar counts the pool as an error and leaves the muted warning out

#### Scenario: Several open pages

- **WHEN** three pages stay open
- **THEN** the host is asked once for all of them, and each page hears of a new count

#### Scenario: Nobody counted lately

- **WHEN** no page was open for more than five minutes
- **THEN** the bar leaves the old count out until there is a new one

### Requirement: Edit at the end of a row

Each property that can change SHALL have **Edit** at the end of its row, and a double click on the row SHALL do the same. Its form SHALL change only this property. **Change properties** in the menu of the dataset SHALL take several changes into one review.

#### Scenario: One property

- **WHEN** the operator opens the form of `atime`
- **THEN** it has no field for another property

#### Scenario: Several properties

- **WHEN** the operator changes `atime` and `quota` through **Change properties** and returns from the review
- **THEN** the form still holds both

### Requirement: Commands in messages

Messages SHALL show commands, options and lines of files as code, and SHALL never show the marks around them.

#### Scenario: Note about a missing option

- **WHEN** the helper lacks an option and a page says so
- **THEN** the option and the command that restarts the helper stand there as code

### Requirement: Values start at the same place

Lists and tables of names and values on one page SHALL give the names the same width.

#### Scenario: Dataset

- **WHEN** the operator opens a dataset
- **THEN** the values of its type and of its properties start at the same place

## MODIFIED Requirements

### Requirement: Storage workspace

The explorer SHALL use the available window for a resource tree, resource tabs, a contextual toolbar and the task panel, and SHALL give every resource tab its own URL.

#### Scenario: Move between resources

- **WHEN** the operator opens the Snapshots tab of a dataset, selects another dataset and uses the browser's Back button
- **THEN** the earlier dataset and tab return, and the tree and task panel keep their state

#### Scenario: Unavailable action

- **WHEN** an action is not possible because of the grant, read-only mode or the resource's state
- **THEN** the toolbar or its menu still shows it as unavailable with the reason

#### Scenario: Edit a property from its row

- **WHEN** the operator chooses **Edit** at the end of the row of a property, or double-clicks the row
- **THEN** a form for that property opens with its current value, its source and what inheriting would lead to, and shows the native command while the operator chooses

#### Scenario: Act on a snapshot

- **WHEN** the operator selects a snapshot in the list
- **THEN** its own page or dialog offers comparison, file restore, clone, rollback and destruction as far as the dataset allows them

### Requirement: Journal entries in the task list

Tasks and the events of the journal SHALL be one list with the time, kind, target, source and status of each: running tasks first, then all others by time, newest first. The panel SHALL read the journal once after the page, and only while it is open in a visible tab. **History** in the menu SHALL show the same list with all events.

#### Scenario: Check history while inspecting a dataset

- **WHEN** a dataset page has loaded with the panel open
- **THEN** the dataset and URL stay selected and one request adds the events to the tasks, as on the page of the history

#### Scenario: One scrub

- **WHEN** a scrub is listed and the journal holds its start, a pause and its end
- **THEN** the list has the scrub and the pause, but neither its start nor its end

#### Scenario: One journal read

- **WHEN** the operator folds and unfolds the panel or moves between resources, or a task changes
- **THEN** the events stay and no further journal request runs until the page is reloaded

#### Scenario: Events out of view

- **WHEN** a page loads with the panel folded or in a hidden tab
- **THEN** the journal request waits until the panel is open and visible

#### Scenario: Updates while tasks are out of view

- **WHEN** a scrub changes state while the panel is folded or scrolled to earlier events
- **THEN** its row shows the latest state once and the events stay, without a second event stream or keepalive timer

#### Scenario: Session expires before opening History

- **WHEN** the request for the events returns HTTP 401
- **THEN** the panel prompts the operator to sign in again and shows no events

#### Scenario: Slow journal

- **WHEN** reading the journal takes long
- **THEN** the page and the tasks are usable and go on meanwhile, and the panel says that the events are loading

#### Scenario: History is empty or unavailable

- **WHEN** the journal has no events, access is denied, the session ended or a read fails
- **THEN** the panel says which of these happened and leaves task progress available

#### Scenario: History without scripts

- **WHEN** JavaScript is disabled
- **THEN** the panel shows the server-rendered tasks and a working link to the full History page without unusable script controls
