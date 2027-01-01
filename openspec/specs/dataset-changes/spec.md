# dataset-changes Specification

## Purpose

How operators review and apply snapshots, property changes and work on existing files within the helper's dataset grant, and when a plan can no longer be used.

## Requirements

### Requirement: Review and verify each dataset change

The explorer SHALL offer dataset changes only within the running helper's explicit scope. It SHALL show the target and native command, bind a plan to one session for two minutes, apply it at most once and verify the result from a fresh reading.

#### Scenario: No dataset grant

- **WHEN** the helper is missing, does not support dataset writes or does not grant the selected dataset
- **THEN** inventory remains available, no dataset plan can be applied and the page explains the missing access

#### Scenario: Expired, foreign or repeated submission

- **WHEN** a plan is submitted after expiry, from another session or concurrently from two tabs
- **THEN** expired and foreign submissions run nothing and competing valid submissions run at most one command

#### Scenario: Native refusal or uncertain result

- **WHEN** the command fails, the reply is lost or the post-write reading cannot confirm the reviewed change
- **THEN** the explorer reports failure or uncertainty without raw diagnostics, automatic retry or rollback, and shows the observed result where available

### Requirement: Snapshots through a reviewed plan

The explorer SHALL create snapshots of an existing dataset, optionally recursive, through a plan that lists every snapshot to be created and refuses existing names.

#### Scenario: Single snapshot without scripts

- **WHEN** a signed-in operator reviews and applies a non-recursive snapshot on a filesystem or volume with JavaScript disabled
- **THEN** the preview names exactly one snapshot and only that snapshot is created

#### Scenario: Recursive snapshot

- **WHEN** the operator previews and applies a recursive snapshot of `tank/media`
- **THEN** the preview and the result list the same snapshots, which appear in the inventory with their creation time

#### Scenario: Name already taken

- **WHEN** a snapshot with that name exists on any affected dataset
- **THEN** the preview refuses it and nothing runs

#### Scenario: Changed subtree

- **WHEN** a descendant is added, removed, renamed or replaced, or a conflicting snapshot appears after review
- **THEN** applying the stale recursive plan creates no snapshots and requires a fresh review

#### Scenario: Invalid snapshot name or incomplete list

- **WHEN** the submitted component contains a dataset separator, snapshot separator or option prefix, or the complete target list cannot be verified or represented within the request limit
- **THEN** no plan is issued and no partial snapshot operation is attempted

### Requirement: Property changes with inheritance preview

The explorer SHALL preview one or several property changes of one dataset together, each with the current and proposed values and sources, affected descendants and effects on existing data or space. It SHALL support setting and inheriting `compression` on filesystems and volumes and `atime` and `recordsize` on filesystems. It SHALL support setting or clearing `quota` on filesystems and `reservation` on filesystems and volumes.

#### Scenario: Override an inherited value

- **WHEN** the operator sets `compression=zstd` on `tank/media`, which inherits `lz4` from `tank`
- **THEN** the preview shows the change from inherited `lz4` to local `zstd`, the descendants that will inherit it and that only new writes are compressed differently

#### Scenario: Return to inheritance

- **WHEN** the operator chooses to inherit a locally set value
- **THEN** the preview shows the value the dataset will inherit and its source, and applying runs `zfs inherit` for that property only

#### Scenario: Override shields a branch

- **WHEN** one descendant has a local override and another inherits through the selected filesystem
- **THEN** the preview distinguishes the unchanged branch from the affected branch and the command changes only the selected dataset's local property

#### Scenario: Change access time or record size

- **WHEN** the operator previews `atime=off` or a supported `recordsize` on a filesystem
- **THEN** the preview explains the effect on future reads or newly created files respectively, and apply verifies the native value and source

#### Scenario: Offer large records

- **WHEN** the host allows records of 16M and the pool has `large_blocks`
- **THEN** every form offers sizes up to 16M; without the feature it stops at 128K, and with an unreadable host limit at 1M

#### Scenario: Set or clear space limits

- **WHEN** an operator sets a quota or reservation or clears it with `none`
- **THEN** the preview distinguishes a hard limit from guaranteed space, describes the impact on descendants or ancestor capacity, and never offers inheritance for either property

#### Scenario: Clear a local limit

- **WHEN** a quota or reservation is cleared with `none`
- **THEN** the preview and verified result distinguish the resulting local zero from a default zero

#### Scenario: Inheritance changed after preview

- **WHEN** an ancestor value, relevant source or affected descendant changes after review, even if the displayed effective value stays the same
- **THEN** the plan is refused without writing and the operator must review the new state

#### Scenario: Unsupported property or value

- **WHEN** a request names a property outside the allowlist, a value the property does not accept, a property invalid for the dataset type, an unsupported feature or an unverifiable inheritance source
- **THEN** it is refused before a plan exists

#### Scenario: Several changes in one review

- **WHEN** the operator chooses values for `atime`, `compression` and `recordsize` of one dataset and submits the form once
- **THEN** one review names every change with its own command in the order it will run, leaves out values already in effect, and one Apply runs them one after another

#### Scenario: Failure among several changes

- **WHEN** the second of three commands fails
- **THEN** the third never runs, and the result names what changed, what failed and what was not tried

#### Scenario: Refused value keeps the form

- **WHEN** one of several entered values is refused
- **THEN** the form returns with the reason, which names the property, and keeps every entry

### Requirement: Synchronous writes

The explorer SHALL show `sync` and support setting it to `standard`, `always` or `disabled` and inheriting it, on filesystems and volumes. It SHALL warn whenever a reviewed change leads to `disabled`.

#### Scenario: Disable synchronous writes

- **WHEN** the operator reviews `sync=disabled` for a dataset, alone, with other changes or in a creation
- **THEN** the review warns that a crash can lose writes that programs were told are safe, and Apply runs the reviewed command

#### Scenario: Inherit a disabled value

- **WHEN** the operator returns `sync` to inheritance and an ancestor has `disabled`
- **THEN** the review shows the same warning

#### Scenario: Other value

- **WHEN** the operator reviews `standard` or `always`
- **THEN** the review shows the change without a warning, and any other value is refused before a plan exists

### Requirement: Default quotas

The explorer SHALL show and set `defaultuserquota` and `defaultgroupquota` on filesystems if the installed OpenZFS supports them, and SHALL clear them with `none`.

#### Scenario: Limit every user

- **WHEN** the operator sets a default user quota on a filesystem
- **THEN** the review says that users with a quota of their own and child datasets are not affected, and Apply runs the reviewed command

#### Scenario: Older OpenZFS

- **WHEN** the installed OpenZFS does not know these properties
- **THEN** the page does not offer them, everything else works, and a direct request is refused with the version it needs

### Requirement: Rewrite existing files

The explorer SHALL offer to rewrite the files of a mounted filesystem, on its own and together with a new compression, if the installed OpenZFS has `zfs rewrite`.

#### Scenario: Compression for existing files

- **WHEN** the operator changes the compression and includes existing files
- **THEN** the review shows both commands and the space snapshots can take, and the rewrite starts after the property is set

#### Scenario: Incremental backups

- **WHEN** the pool has the feature `physical_rewrite` enabled
- **THEN** the rewrite keeps the birth times of the blocks, so that the next incremental send leaves them out, and the review says that its first use activates the feature

#### Scenario: Older OpenZFS

- **WHEN** the installed OpenZFS has no `zfs rewrite`
- **THEN** the explorer does not offer it, and a direct request is refused

### Requirement: Change the record size of existing files

The explorer SHALL copy a filesystem to a new one with the chosen record size, compare both and swap their names. It SHALL keep the original.

#### Scenario: Verified copy

- **WHEN** the copy matches the original
- **THEN** the new filesystem has the name, mountpoint and local properties of the original, which stays unmounted under a name ending in `-old`

#### Scenario: Shared dataset

- **WHEN** OpenZFS shares the original over NFS or SMB
- **THEN** the copy is not shared before the swap, and the dataset is shared again after the swap or a failed swap

#### Scenario: Property changed during the work

- **WHEN** a property of the original changes before the swap
- **THEN** the work fails, and the original keeps its name and the change

#### Scenario: Rollback during the work

- **WHEN** the original is rolled back before the swap, with the explorer or by hand
- **THEN** the rollback succeeds, and the work fails without replacing the original

#### Scenario: Copy fails or differs

- **WHEN** a step fails, or the comparison finds a difference
- **THEN** the original is mounted writable under its own name, and the task names the reason

#### Scenario: Programs write or read

- **WHEN** a program has a file open for writing
- **THEN** the work ends before anything is copied
- **WHEN** a program still uses the original after the comparison
- **THEN** the work waits until it can be unmounted

#### Scenario: Unsupported dataset

- **WHEN** the dataset is a pool root or a volume, or has children, a reservation or a key of its own
- **THEN** the review is refused with the reason

### Requirement: Observe and stop long work

The helper SHALL run one job on files at a time and SHALL report and stop it only within the dataset grant.

#### Scenario: Stop

- **WHEN** the operator stops the work
- **THEN** the task ends as cancelled and the original is writable under its own name

#### Scenario: Second job

- **WHEN** a job runs and another is requested
- **THEN** the second is refused and the first goes on

#### Scenario: Helper ends during a job

- **WHEN** the helper stops while a job runs
- **THEN** the next helper reports an unknown outcome for it

### Requirement: Pool upgrade

The explorer SHALL upgrade a pool only after a review that names each feature, says that the step cannot be undone and asks for the exact name of the pool.

#### Scenario: Boot pool

- **WHEN** the pool holds `/boot`
- **THEN** the review warns that the boot loader may no longer read it, and the operator may continue

#### Scenario: Older system

- **WHEN** a feature came with OpenZFS 2.3
- **THEN** the review says that earlier releases can no longer import the pool

#### Scenario: Changed meanwhile

- **WHEN** a feature was enabled in a shell after the review
- **THEN** nothing runs and the new review shows the rest

#### Scenario: Some features fail

- **WHEN** the command ends with an error
- **THEN** the result lists what is enabled now

#### Scenario: Suspended pool

- **WHEN** the health of the pool is `SUSPENDED`, at the review or when the helper is about to start the command
- **THEN** nothing runs, because the command cannot succeed, and the page names `zpool clear` for the time when the devices are back
