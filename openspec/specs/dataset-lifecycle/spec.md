# dataset-lifecycle Specification

## Purpose

How operators create, clone, roll back, destroy and encrypt datasets inside the helper's grant, compare snapshots and restore a single file, each through a reviewed plan.

## Requirements

### Requirement: Destroy several snapshots together

The explorer SHALL destroy a selection of snapshots of one dataset with one reviewed command after the operator types the name of the dataset, and SHALL show the native estimate of the space the selection frees together.

#### Scenario: Shared blocks

- **WHEN** two snapshots hold the same deleted file and the operator selects both
- **THEN** the review lists both and the space of the file, and Apply removes exactly these two

#### Scenario: Selected snapshot is gone

- **WHEN** one of the selected snapshots no longer exists at review or Apply
- **THEN** the selection is refused and no snapshot is destroyed

#### Scenario: Held or cloned snapshot

- **WHEN** a selected snapshot has a hold or a dependent clone
- **THEN** the review names it and issues no plan

### Requirement: Create filesystems and volumes

The explorer SHALL create a filesystem or volume below a granted filesystem through a reviewed plan that lists every explicit property and the native command. Presets SHALL only propose explicit values the operator can remove and SHALL NOT copy inherited values.

#### Scenario: Filesystem from a preset

- **WHEN** the operator chooses the Media preset for `tank/media/films` and applies the plan
- **THEN** the preview shows `recordsize=1M` and `atime=off` as local choices, compression as inherited, and the created filesystem reports exactly those local values

#### Scenario: Volume

- **WHEN** the operator creates `tank/media/vm-disk` with a size and the VM volume preset
- **THEN** one `zfs create -V` runs, and the volume reports the reviewed size and block size

#### Scenario: Invalid or occupied name

- **WHEN** the name is taken, contains an invalid component or option prefix, lies outside the grant or below a volume
- **THEN** no plan is issued

### Requirement: Choose the mountpoint

Zino SHALL let the operator choose the mountpoint of a granted filesystem and SHALL refuse any path whose use could hide data or directories of the system. Only a mounted filesystem SHALL move, and inheriting again SHALL pass the same checks.

#### Scenario: A free path

- **WHEN** the operator chooses a missing path below directories that belong to root and only root can write to
- **THEN** the filesystem is mounted there and the page shows the new path

#### Scenario: A path in use

- **WHEN** the path is a directory with contents, a symlink, or in a directory of the system, belongs to another dataset or lies below a directory that someone other than root can change
- **THEN** the helper refuses it before anything changes

#### Scenario: A shared filesystem

- **WHEN** Zino shares the filesystem or a child that would move along
- **THEN** the change is refused and names that share

#### Scenario: Children

- **WHEN** other filesystems inherit the mountpoint
- **THEN** the review lists where each of them moves

#### Scenario: A busy filesystem

- **WHEN** a program uses the filesystem or one that would move along
- **THEN** nothing moves and the page names the filesystem

### Requirement: Shares follow their dataset

Zino SHALL bring back native shares of a filesystem that it unlocks and keep managed shares from pointing nowhere.

#### Scenario: Unlock a shared filesystem

- **WHEN** the operator unlocks a filesystem with `sharenfs` set
- **THEN** the review lists `zfs share`, and the export is active afterwards

#### Scenario: Destroy a shared filesystem

- **WHEN** a filesystem or one of its descendants has a managed share
- **THEN** the review refuses to destroy it, names the shared filesystem and links to the shares

### Requirement: Protect replication bookmarks

The explorer and helper SHALL refuse dataset destruction or rollback if the operation would remove a bookmark or if they cannot determine which bookmarks are at risk.

#### Scenario: Bookmarks at risk

- **WHEN** a dataset has a bookmark and the operator requests deletion of the dataset or rollback to a snapshot older than that bookmark
- **THEN** the preview names the bookmark, no plan is issued and a direct helper request runs no write

#### Scenario: Bookmark added after review

- **WHEN** a bookmark at risk appears after review or a fresh bookmark reading fails
- **THEN** Apply stops without running the destructive command

### Requirement: Destroy with typed confirmation

The explorer SHALL destroy a dataset without child datasets, together with its own snapshots, or snapshots by name, only after the operator types the full target name. The preview SHALL list everything that will be lost and SHALL refuse targets with holds or dependent clones.

#### Scenario: Leaf dataset with snapshots

- **WHEN** the operator types `tank/media/old` for a filesystem with two snapshots and applies the plan
- **THEN** the dataset and both snapshots are gone and nothing else changed

#### Scenario: Blocked destroy

- **WHEN** the target is the grant root, has child datasets, or it or one of its snapshots has a hold or a dependent clone
- **THEN** the preview names the blocker and no plan is issued

#### Scenario: Deferred clone origin

- **WHEN** a clone's origin snapshot is marked for deferred destruction
- **THEN** the clone destroy preview refuses, since destroying it could also remove the origin

#### Scenario: Recursive snapshot destroy

- **WHEN** the operator destroys `tank/media@old` with descendants and the set of affected snapshots changes after review
- **THEN** the plan is refused without destroying anything

### Requirement: Clones and rollback

The explorer SHALL create a clone of a snapshot inside the grant and SHALL roll a dataset back to a snapshot. Rolling back past newer snapshots SHALL require typed confirmation and list them; it SHALL NOT destroy clones.

#### Scenario: Roll back to the latest snapshot

- **WHEN** a file was changed after `tank/media/docs@before` and the operator rolls back
- **THEN** the file has its content from the snapshot and the preview had stated that later writes are lost

#### Scenario: Newer snapshots

- **WHEN** newer snapshots exist and one has a dependent clone or a hold
- **THEN** no plan is issued; without such dependents the preview lists each newer snapshot that `-r` will destroy

#### Scenario: Clone

- **WHEN** the operator clones `tank/media@daily` to `tank/media/check`
- **THEN** the clone appears with that origin and the snapshot can no longer be destroyed without first removing the clone

### Requirement: Compare snapshots and restore a file

The explorer SHALL show the changes between two snapshots of a dataset or between a snapshot and the live dataset, and SHALL restore one regular file from a snapshot to a new name in the same directory and verify its contents. A comparison SHALL list at most 1,000 entries within 256 KiB. A restore SHALL copy at most 1 GiB and only what fits the space available to the dataset, and the preview SHALL say that extended attributes, ACLs and sparse regions are not preserved.

#### Scenario: Restore a test file

- **WHEN** a test file was deleted after `tank/media/docs@daily` and the operator restores it as `report.restored`
- **THEN** the new file has the same contents, owner, group, mode and modification time as in the snapshot, and the result reports the verified size

#### Scenario: Restore a file with an ACL

- **WHEN** a file in a snapshot has an access ACL
- **THEN** the restored file has none, the review shows its new mode, and that mode allows the group and others only what the mask and every named entry allow as well, so that nobody gets more than before

#### Scenario: Unsafe restore

- **WHEN** the source is a symlink, a directory, crosses a mount, exceeds the size limit, has setuid or setgid bits, or the target name exists
- **THEN** nothing is written and the preview explains why

#### Scenario: Target directory not writable by the operator

- **WHEN** the operator's account could not create a file in the target directory itself, for example another user's `.ssh`
- **THEN** no plan is issued, a request that bypasses the preview is refused before staging and nothing is written

#### Scenario: Compare

- **WHEN** the operator compares two snapshots
- **THEN** created, removed, modified and renamed entries appear with sanitized names, the list is bounded and a truncated list says so

### Requirement: Encryption and keys

The explorer SHALL create passphrase-encrypted filesystems and load, unload and change keys, accepting the passphrase only at Apply and never storing, logging or returning it. A new passphrase SHALL have 8 to 512 bytes without control characters.

#### Scenario: Encrypted filesystem

- **WHEN** the operator creates `tank/media/private` with a passphrase entered twice at Apply
- **THEN** it is an encryption root with its key loaded, and neither the plan, the result, the logs nor pool history contain the passphrase

#### Scenario: Unload and load

- **WHEN** the operator unloads the key of an unused encryption root and later loads it with the passphrase
- **THEN** the filesystem is unmounted and locked in between, and mounted again afterwards

#### Scenario: Load a key that several filesystems use

- **WHEN** the operator loads the key of an encryption root whose descendants or clones use it too
- **THEN** the review lists what is mounted where and what stays unmounted and why, and the helper mounts those with `canmount=on` and a mountpoint outside the directories of the system, each checked again before its mount and a filesystem before those inside it

#### Scenario: A mount fails after the key is loaded

- **WHEN** one of these filesystems cannot be mounted, was replaced meanwhile or the grant changed
- **THEN** nothing further is mounted, and the result names every filesystem that is left

#### Scenario: Unload a key in use

- **WHEN** other mounted filesystems use the key or lie inside the filesystem that would be unmounted
- **THEN** no plan is issued, and the refusal names the command that unmounts each of them, innermost first

#### Scenario: Filesystem that does not mount

- **WHEN** the operator loads the key of an encryption root with `canmount=off`
- **THEN** the preview announces no mount, and the key is loaded while the filesystem stays unmounted

#### Scenario: Grant replaced while a key loads

- **WHEN** the granted dataset is replaced between loading the key and mounting the filesystem
- **THEN** the helper does not mount it, and the result says that only part of the operation completed

#### Scenario: Wrong passphrase or busy filesystem

- **WHEN** the passphrase is wrong or the filesystem is busy
- **THEN** the key state is unchanged and the result says so without the native diagnostic

#### Scenario: Change a key

- **WHEN** the operator changes a loaded encryption root's key using a new passphrase entered twice and later locks it
- **THEN** the old passphrase no longer unlocks it, and the new one does

#### Scenario: Configured key file

- **WHEN** the operator loads a root configured to use a protected local passphrase file
- **THEN** the helper loads only from that file without changing the configured path; a file that is not a regular file of root with mode `0400` or `0600`, or that is reached through a symlink, is refused

#### Scenario: Change a key stored in a file

- **WHEN** the operator asks to change the key of a root configured with a key file
- **THEN** no plan is issued and the helper refuses a request that bypasses the preview, so the configured key location stays unchanged

#### Scenario: Key shared outside the grant

- **WHEN** a dataset outside the grant depends on the selected encryption root
- **THEN** no key change is planned and the helper refuses a request that bypasses the preview

### Requirement: Reset overrides below a dataset

The explorer SHALL remove local values of `compression`, `atime` or `recordsize` from a dataset and its descendants with one recursive `zfs inherit`, previewing every override removed and the value each dataset will inherit.

#### Scenario: Reset a branch

- **WHEN** two descendants of `tank/media` set `compression` locally and the operator resets it
- **THEN** the preview lists both with the value they will inherit, and afterwards no descendant reports a local value
