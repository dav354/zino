## ADDED Requirements

### Requirement: Previous Versions

Zino SHALL offer the snapshots of a shared filesystem as Previous Versions only on request.

#### Scenario: A former version

- **WHEN** a Windows client asks for the versions of a file that two snapshots hold
- **THEN** it gets both with their times and cannot change them

#### Scenario: Snapshots that do not fit

- **WHEN** some snapshots carry no time in their name, or the filesystem has mounted children
- **THEN** the form says that their versions do not appear

### Requirement: Mac clients

Zino SHALL set the options for Mac clients for all its shares together, and require a size limit for each Time Machine target.

#### Scenario: Time Machine

- **WHEN** a share is a Time Machine target and `avahi-daemon` runs
- **THEN** Samba announces it with the chosen size limit

### Requirement: Guest access

Zino SHALL open a share to guests only after a warning in the review, and read-only unless the operator chooses otherwise.

#### Scenario: A guest

- **WHEN** a client connects without an account to a share with guest access
- **THEN** it can read and cannot write
- **AND** every other share still refuses it

### Requirement: NFS server settings

Zino SHALL change NFS versions and threads only in a file of its own and SHALL say whether clients are interrupted.

#### Scenario: A value from another file

- **WHEN** another file sets the same value and takes precedence
- **THEN** Zino names that file and refuses the change

### Requirement: Connected NFS clients

Zino SHALL show the clients connected to the NFS server when a helper with the share grant runs.

#### Scenario: One client

- **WHEN** a client has mounted an export
- **THEN** the page shows its address and protocol version, and says that NFS 3 clients are not listed

### Requirement: Adoption preview

Zino SHALL show how it would write an external share and SHALL never edit a file it does not own.

#### Scenario: Options that Zino cannot express

- **WHEN** the external share has an option that Zino does not write
- **THEN** the preview names the option and what is lost without it

#### Scenario: Both definitions

- **WHEN** the external definition still exists
- **THEN** Zino does not write its own

### Requirement: A dataset and its share in one form

Zino SHALL create a filesystem, its permissions and its share after one review and SHALL stop at the first failure.

#### Scenario: The share fails

- **WHEN** the server refuses the new share
- **THEN** the result names the filesystem and the permissions as done and the share as failed
