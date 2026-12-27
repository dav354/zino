# explorer-ui Specification

## Purpose

How the browser and the versioned read API present the same observations, their source and their freshness, and how the workspace opens actions and shows tasks.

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
- **THEN** the panel opens with safe defaults and resizing and live task updates still work

### Requirement: Dashboard metrics

The dashboard SHALL identify current ARC, CPU, pressure, network and disk readings with units, freshness and source. The page of a pool SHALL show the load of its disks and the page of a disk its own load. Other pages SHALL NOT subscribe to metrics.

#### Scenario: Current and missing values

- **WHEN** a dashboard receives a partial sample
- **THEN** available values show units and sample time, unavailable measurements are distinguished from zero

#### Scenario: Interrupted metrics connection

- **WHEN** the metrics stream disconnects while task updates continue
- **THEN** retained measurements are marked stale until a new sample arrives and neither the task state nor its connection status changes as a result

#### Scenario: Dashboard without scripting

- **WHEN** the operator opens the dashboard or a pool with scripts disabled
- **THEN** the page explains that the charts need scripting, keeps the inventory accessible and requests no metrics stream

### Requirement: Built-in palettes

The theme control SHALL also offer Nord, Dracula, Gruvbox Dark and Light, Rosé Pine and Dawn, GitHub Dark and Light, Catppuccin Mocha and Latte, Solarized Dark and Light, Tokyo Night and One Dark with their original colors. Each palette's main text SHALL reach 4.5:1; states SHALL stay recognizable from their text, not color alone.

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

### Requirement: Storage workspace

The explorer SHALL use the available window for a resource tree, resource tabs, a contextual toolbar and the task panel, and SHALL give every resource tab its own URL.

#### Scenario: Move between resources

- **WHEN** the operator opens the Snapshots tab of a dataset, selects another dataset and uses the browser's Back button
- **THEN** the earlier dataset and tab return, and the tree and task panel keep their state

#### Scenario: Unavailable action

- **WHEN** an action is not possible because of the grant, read-only mode or the resource's state
- **THEN** the toolbar or its menu still shows it as unavailable with the reason

#### Scenario: Edit a property from its row

- **WHEN** the operator clicks the row of a property that may change
- **THEN** a form for that property opens with its current value, its source and what inheriting would lead to, and shows the native command while the operator chooses

#### Scenario: Act on a snapshot

- **WHEN** the operator selects a snapshot in the list
- **THEN** its own page or dialog offers comparison, file restore, clone, rollback and destruction as far as the dataset allows them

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

#### Scenario: Close a dialog early

- **WHEN** the operator closes the dialog while a review or an Apply is still being answered
- **THEN** the review is dropped, and the result of Apply opens the dialog again and refreshes the page behind it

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
- **THEN** the default presentation remains usable and no external assets load

### Requirement: Visible freshness

The explorer SHALL distinguish a successful empty result, current observation, partial failure and stale data.

#### Scenario: Refresh failure

- **WHEN** a refresh fails after a valid reading
- **THEN** any retained reading is labeled stale with its observation time and an actionable sanitized error

#### Scenario: Host with no pools

- **WHEN** a live host successfully reports zero imported pools
- **THEN** the dashboard shows a valid empty state without offering to create a pool or showing invented data

#### Scenario: Host without OpenZFS

- **WHEN** the OpenZFS tools are not installed
- **THEN** the dashboard names the missing packages once instead of one error for each reading, and still shows the load of the host

### Requirement: Task panel on every page

Every page SHALL show a task panel with start time, origin, target, kind, progress and state, rendered from the shared snapshot and updated live when scripts are available. It SHALL name an account in parentheses behind the origin only where Zino knows it: for its own changes, and for a scrub on the same pool that began while such a change of this `serve` started one.

#### Scenario: Navigation keeps the panel

- **WHEN** the user moves from the dashboard to a pool and a dataset during a scrub
- **THEN** each page shows the same task with current progress

#### Scenario: Without JavaScript

- **WHEN** a browser does not run scripts
- **THEN** the panel shows the tasks as of page load and the inventory works as before

#### Scenario: Unknown values

- **WHEN** the rate or remaining time is not known
- **THEN** the panel shows it as unknown instead of a guess or zero

#### Scenario: Scrub started through Zino

- **WHEN** `alice` starts one scrub in the browser and another scrub starts over SSH
- **THEN** the first shows `Zino (alice)`, and the second shows only its origin without an account

### Requirement: Show that an answer is pending

The pressed button and the dialog or workspace that waits for an answer SHALL show it after 200 ms without color or a layout shift, mark themselves `aria-busy`, and stand still under `prefers-reduced-motion`.

#### Scenario: Slow review

- **WHEN** a review, an Apply or a page change takes longer than 200 ms
- **THEN** a thin line shows where the answer will appear and on the pressed button, and disappears with the answer

#### Scenario: Apply pressed twice

- **WHEN** the operator presses Apply again while it runs, and the connection then fails
- **THEN** the browser has sent it once

### Requirement: Journal entries in the task list

The task list SHALL load journal entries below the tasks once after the page, and only while the panel is open in a visible tab, because each reading starts `journalctl`. It SHALL keep live task updates independent of that reading and retain the full-page fallback.

#### Scenario: Check history while inspecting a dataset

- **WHEN** a dataset page has loaded with the panel open
- **THEN** the dataset and URL stay selected and one request adds the same entries as the full page, newest first, with time, source, unit or pool, and message rendered as text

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

- **WHEN** the request for earlier events returns HTTP 401
- **THEN** the panel prompts the operator to sign in again and shows no entries

#### Scenario: Slow journal

- **WHEN** reading the journal takes long
- **THEN** the page and the tasks are usable meanwhile and the panel says that the events are loading

#### Scenario: History is empty or unavailable

- **WHEN** history returns no entries, access is denied, the session ended or a read fails
- **THEN** the list says which of these happened and leaves task progress available

#### Scenario: History without scripts

- **WHEN** JavaScript is disabled
- **THEN** the panel shows the server-rendered tasks and a working link to the full History page without unusable script controls

### Requirement: Devices of a pool

The pool page SHALL list every device the pool reports with its symbol, model, serial number, size, state, temperature, recent load and error counts, and each group with its role and how many of its disks may fail. It SHALL draw each disk by its medium and width as far as the kernel reports them, and name that kind in text. On narrow screens the table SHALL scroll instead of hiding columns.

#### Scenario: Log, cache and spare

- **WHEN** a pool has special, dedup, log, cache or spare devices beside its data
- **THEN** the page lists them with their role, and a spare that is available does not count as a problem

#### Scenario: Long device names

- **WHEN** a pool names its disks by a long name, such as one from `/dev/disk/by-id`
- **THEN** the page shows the kernel name of a found disk or the end of the long name, tells all disks of the pool apart, and keeps the full name in a tooltip and on the page of the disk
- **AND** commands and links use the name and GUID of ZFS

#### Scenario: Many disks

- **WHEN** a pool has more than twelve disks
- **THEN** a grid of disk symbols by group stands above the table, healthy groups start folded, and groups with a member that is not healthy or has errors start open
- **AND** a choice made by hand survives live updates, and without scripts every group is open

#### Scenario: Sorted devices

- **WHEN** the operator sorts the devices by a column
- **THEN** the disks of a group stay below their group

#### Scenario: Unknown disk

- **WHEN** a device is a file, belongs to a virtual machine or is gone
- **THEN** the page uses a neutral symbol, claims no medium and does not look up a disk that may have taken its name

#### Scenario: Load of a disk

- **WHEN** the operator opens the page after the server has sampled for some time
- **THEN** each disk shows how busy it was during the last hour, and a gap stays a gap

### Requirement: Local times

Pages SHALL show times short and in the time zone of the browser, with the exact UTC time as tooltip. Without scripts they SHALL show UTC.

#### Scenario: Another time zone

- **WHEN** a browser in Berlin opens a page read at 23:21:51 UTC
- **THEN** it shows 00:21:51, and the tooltip shows the UTC time

#### Scenario: Times without scripts

- **WHEN** scripts are disabled
- **THEN** the same place shows date and time marked as UTC

### Requirement: Redundancy of a pool

The dashboard and the pool page SHALL say how many disks may still fail in the worst case. They SHALL NOT claim more than native status proves, and SHALL say unknown for a layout or state they cannot judge.

#### Scenario: Different groups

- **WHEN** a pool has a RAIDZ2 group and a special mirror, both healthy
- **THEN** the page says that one disk may fail, because the mirror is the weakest group

#### Scenario: Disk lost

- **WHEN** a disk of a RAIDZ1 group is faulted
- **THEN** both pages name the disk and say that the group has no redundancy left and that one more failed disk loses the pool

#### Scenario: Never redundant

- **WHEN** a pool consists of single disks
- **THEN** it says that no disk may fail, without calling this a problem

#### Scenario: Resilver

- **WHEN** a resilver runs
- **THEN** the disks it writes do not count until it ends, and without their names the redundancy is unknown
