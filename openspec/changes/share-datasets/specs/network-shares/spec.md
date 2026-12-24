## ADDED Requirements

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

Zino SHALL collect share changes in a draft and change the host only after a review of the whole difference.

#### Scenario: Visible draft

- **WHEN** a draft holds two changes
- **THEN** every page shows their number and offers review and discard, and the host is unchanged

#### Scenario: File changed meanwhile

- **WHEN** an owned file changes between review and apply
- **THEN** nothing is applied and the review shows the new difference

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
- **THEN** the review refuses it

### Requirement: Restart the NFS server on request

Zino SHALL restart the NFS server only through an action of its own with a review, and never as part of another change.

#### Scenario: A restart

- **WHEN** the operator chooses **Restart NFS server…** and the server runs
- **THEN** the review warns that every NFS client is interrupted and lists the exports that become active or end
- **AND** the result says whether the server runs again

#### Scenario: A stopped server

- **WHEN** the NFS server does not run
- **THEN** the action is not offered and the helper refuses it

### Requirement: Only mounted datasets are shared

Every managed share SHALL refuse access while its filesystem is not mounted.

#### Scenario: Unmounted filesystem

- **WHEN** a client connects over SMB or NFS while the filesystem is not mounted
- **THEN** access fails and the directory below the mountpoint stays hidden

#### Scenario: Mounted again

- **WHEN** the filesystem is mounted again
- **THEN** clients can connect without a further step in Zino

### Requirement: SMB access per account

A managed SMB share SHALL name at least one account or group and give each read or write access.

#### Scenario: Read and write

- **WHEN** Anna may write and Ben may read
- **THEN** both can open the share, and only Anna can create a file

#### Scenario: Filesystem permissions forbid it

- **WHEN** an account may write to the share but not to its top directory
- **THEN** the review says so and offers to change owner, group or mode

### Requirement: Access ends when it is taken away

Zino SHALL disconnect the clients of an SMB share whose access it changes or that it removes.

#### Scenario: Removed share in use

- **WHEN** the operator removes a share that a client has open
- **THEN** the review names the client, and after applying the client can no longer read or write

### Requirement: NFS export options

The export form SHALL explain each option, show the resulting line and warn about `no_root_squash` and `async`.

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
