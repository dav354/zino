# network-shares Specification

## Purpose

How Zino shows the SMB shares and NFS exports of a host, changes only those in its own native files, and keeps them working without Zino. [ADR 0005](../../../docs/decisions/0005-native-configuration-dropins.md) says which files it owns, [ADR 0033](../../../docs/decisions/0033-share-grants-and-smb-passwords.md) who may change them, and the [guest lab](../../../tests/vm/README.md#shares) what was measured.

## Requirements

### Requirement: Shares and their origin

Zino SHALL list the SMB shares and NFS exports of the host with their dataset, access and origin, without changing them.

#### Scenario: Shares from several sources

- **WHEN** exports come from Zino's file, `sharenfs` and `/etc/exports`
- **THEN** each is listed as managed, OpenZFS or external, and only the managed one can be edited

#### Scenario: Saved but not active

- **WHEN** another tool saved an export that the server has not loaded
- **THEN** it is shown as not active

#### Scenario: Missing packages

- **WHEN** neither Samba nor an NFS server is installed
- **THEN** the tree has no Shares entry

#### Scenario: Foreign content in an owned file

- **WHEN** an owned file contains something Zino would not write
- **THEN** its shares are shown as a conflict and cannot be changed

### Requirement: Draft before apply

Zino SHALL collect share changes in one draft for the host, kept in the memory of `serve`, and change the host only after a review of the whole difference. A share made [together with its filesystem](#requirement-a-dataset-and-its-share-in-one-form) is reviewed there instead.

#### Scenario: Visible draft

- **WHEN** a draft holds two changes
- **THEN** every page shows their number and offers review and discard, and the host is unchanged

#### Scenario: File changed meanwhile

- **WHEN** an owned file or a foreign export changes between review and apply
- **THEN** nothing is applied, the draft stays and a new review shows the difference

#### Scenario: Foreign edits become active

- **WHEN** applying NFS changes would also activate exports that others saved
- **THEN** the review lists them before the confirmation

### Requirement: Safe application

Zino SHALL check the complete configuration before replacing an owned file, verify the effective state afterwards and restore the former file on failure.

#### Scenario: Samba would not start

- **WHEN** the complete Samba configuration with the new file is invalid
- **THEN** the file is not replaced and the running shares are unchanged

#### Scenario: Export not accepted

- **WHEN** the active exports differ from the reviewed ones after applying
- **THEN** the former file is restored and the result names the refused export

#### Scenario: Name used elsewhere

- **WHEN** the share name exists in another Samba file
- **THEN** the form refuses it

### Requirement: Only mounted datasets are shared

Every managed share SHALL refuse access while its filesystem is not mounted.

#### Scenario: Unmounted filesystem

- **WHEN** a client connects over SMB or NFS while the filesystem is not mounted
- **THEN** access fails and the directory below the mountpoint stays hidden

#### Scenario: Mounted again

- **WHEN** the filesystem is mounted again
- **THEN** clients can connect without a further step in Zino

### Requirement: A dataset and its share in one form

Zino SHALL create a filesystem, its permissions and its share after one review and SHALL stop at the first failure. It SHALL undo and destroy nothing that is done.

#### Scenario: The share fails

- **WHEN** the server refuses the new share
- **THEN** the result names the filesystem and the permissions as done and the share as failed

#### Scenario: The new filesystem differs from the review

- **WHEN** a plan made after the creation differs in more than the GUID
- **THEN** that step and those after it do not run, and the result names them

#### Scenario: Other changes wait in the draft

- **WHEN** the draft holds changes to other shares
- **THEN** Zino refuses to create a filesystem with a share and changes neither

### Requirement: Adoption preview

Zino SHALL show how it would write an external share and SHALL never edit a file it does not own.

#### Scenario: Options that Zino cannot express

- **WHEN** the external share has an option that Zino does not write
- **THEN** the preview names the option and what is lost without it
- **AND** it warns if the option may protect something or is unknown

#### Scenario: Settings that can hold a secret

- **WHEN** the external share runs a command or has an unknown setting
- **THEN** the preview names the setting without its value

#### Scenario: Both definitions

- **WHEN** the external definition still exists
- **THEN** Zino refuses to save its own, names what has to go and keeps the values of the form

#### Scenario: After the removal

- **WHEN** the administrator removed the external definition and saves the same form again
- **THEN** the share waits in the draft like any other

### Requirement: SMB access per account

A managed SMB share SHALL give each named account or group read or write access. It SHALL name at least one unless [guests](#requirement-guest-access) may come.

#### Scenario: Read and write

- **WHEN** Anna may write and Ben may read
- **THEN** both can open the share, and only Anna can create a file

#### Scenario: Filesystem permissions forbid it

- **WHEN** an account may write to the share but not to its top directory
- **THEN** the review says so and points to **Owner and permissions**

### Requirement: Access ends when it is taken away

Zino SHALL disconnect the clients of an SMB share whose access it changes or that it removes.

#### Scenario: Removed share in use

- **WHEN** the operator removes a share that a client has open
- **THEN** the review names the client, and after applying the client can no longer read or write

### Requirement: SMB passwords

Zino SHALL set SMB passwords only for existing Linux accounts and never show, keep or log them.

#### Scenario: Set a password

- **WHEN** the operator enters the same valid password twice while applying
- **THEN** the account can sign in over SMB, and its Linux password is unchanged

#### Scenario: Weak or empty password

- **WHEN** the password is empty or shorter than Samba's minimum length
- **THEN** it is refused before any native command runs

#### Scenario: System account

- **WHEN** a request names root or a system account
- **THEN** the helper refuses it

#### Scenario: Samba also sets Linux passwords

- **WHEN** `unix password sync` is on or cannot be read, and an account belongs to a group whose members can become root, by its primary or a further group
- **THEN** the page names the account and shows the line for `smb.conf` that turns the sync off, and the helper refuses to set or enable its password, but still disables and removes it

#### Scenario: Other accounts with the sync on

- **WHEN** `unix password sync` is on and an account belongs to no such group
- **THEN** its SMB password can be set and enabled

### Requirement: Guest access

Zino SHALL open a share to guests only after a warning in the review, and read-only unless the operator chooses otherwise.

#### Scenario: A guest

- **WHEN** a client connects without an account to a share with guest access
- **THEN** it can read and cannot write
- **AND** every other share still refuses it

#### Scenario: Samba refuses guests

- **WHEN** `map to guest` keeps guests out
- **THEN** the review says so

### Requirement: Previous Versions

Zino SHALL offer the snapshots of a shared filesystem as Previous Versions only on request.

#### Scenario: A former version

- **WHEN** a Windows client asks for the versions of a file that two snapshots hold
- **THEN** it gets both with their times and cannot change them

#### Scenario: Snapshots that do not fit

- **WHEN** some snapshots carry no time in their name, or the filesystem has mounted children
- **THEN** the form says how many never appear, and names the children whose files do not open

#### Scenario: A pattern of one's own

- **WHEN** a request names a pattern that is no date with an optional time
- **THEN** nothing is saved

### Requirement: Mac clients

Zino SHALL set the options for Mac clients for all its shares together, and require a size limit for each Time Machine target.

#### Scenario: Time Machine

- **WHEN** a share is a Time Machine target and `avahi-daemon` runs
- **THEN** Samba announces it with the chosen size limit

#### Scenario: One switch

- **WHEN** the operator changes the options for Mac clients in one share
- **THEN** all shares of Zino change in the same review, which names external shares without these options

#### Scenario: A target without its options

- **WHEN** the options are switched off while a share is a Time Machine target, or a target has no limit or nobody who may write
- **THEN** Zino names the reason and saves nothing

### Requirement: NFS export options

The export form SHALL explain each option, show the resulting line and warn about `no_root_squash` and `async`.

#### Scenario: Risky options

- **WHEN** an export trusts root or answers before data is stored
- **THEN** the form shows the resulting line, and the review repeats the warning

#### Scenario: Descendants

- **WHEN** the shared filesystem has mounted descendants and the export does not include them
- **THEN** the review says that clients see them as empty directories

### Requirement: Programs of NFS clients

Zino SHALL set `setuid=off` and `devices=off` on every filesystem that an export offers for writing, unless the operator allows both for this export.

#### Scenario: Default

- **WHEN** a client may write to an export and leaves a setuid program there
- **THEN** another account on the host runs it without the rights of its owner, also in a mounted child that the export offers

#### Scenario: Allowed on request

- **WHEN** the operator allows setuid programs and device files
- **THEN** the review warns, and both properties are on afterwards

#### Scenario: Properties cannot change

- **WHEN** setting them fails or a fresh reading does not show them
- **THEN** the helper leaves the exports as they were

### Requirement: NFS server settings

Zino SHALL change NFS versions and threads only in a file of its own, together with the restart that brings them into use, and SHALL say whether clients are interrupted. At least one version SHALL stay on.

#### Scenario: New settings

- **WHEN** the operator applies other versions and another number of threads
- **THEN** the review names the restart and the connected clients with NFS 4.0
- **AND** the change succeeds only if the running server then has exactly these settings

#### Scenario: Settings that do not come into use

- **WHEN** `nfsconf` or the restarted server shows another value
- **THEN** Zino restores its former file, restarts the server again if it had restarted, and names the value

#### Scenario: A change by hand

- **WHEN** Zino's file holds anything that Zino does not write
- **THEN** Zino leaves it alone and refuses the change

#### Scenario: A value from another file

- **WHEN** another file sets the same value and takes precedence
- **THEN** Zino names that file and refuses the change

### Requirement: Restart the NFS server on request

Zino SHALL restart the NFS server only after a review that warns about it: as an action of its own or to bring [new server settings](#requirement-nfs-server-settings) into use. A change to an export SHALL never restart it.

#### Scenario: A restart

- **WHEN** the operator chooses **Restart NFS server** and the server runs
- **THEN** the review warns that every NFS client is interrupted, names the connected clients with NFS 4.0 and lists the exports that become active or end
- **AND** the result says whether the server runs again

#### Scenario: A stopped server

- **WHEN** the NFS server does not run
- **THEN** the action is not offered and the helper refuses it

### Requirement: Connected NFS clients

Zino SHALL show the clients connected to the NFS server when a helper with the share grant runs.

#### Scenario: One client

- **WHEN** a client has mounted an export
- **THEN** the page shows its address and protocol version, and says that NFS 3 clients are not listed

#### Scenario: No answer

- **WHEN** no such helper runs, or it answers slowly
- **THEN** the page still shows every share without waiting for it
