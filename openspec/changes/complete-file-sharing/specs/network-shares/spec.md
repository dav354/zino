## ADDED Requirements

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

### Requirement: Guest access

Zino SHALL open a share to guests only after a warning in the review, and read-only unless the operator chooses otherwise.

#### Scenario: A guest

- **WHEN** a client connects without an account to a share with guest access
- **THEN** it can read and cannot write
- **AND** every other share still refuses it

#### Scenario: Samba refuses guests

- **WHEN** `map to guest` keeps guests out
- **THEN** the review says so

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

### Requirement: Connected NFS clients

Zino SHALL show the clients connected to the NFS server when a helper with the share grant runs.

#### Scenario: One client

- **WHEN** a client has mounted an export
- **THEN** the page shows its address and protocol version, and says that NFS 3 clients are not listed

#### Scenario: No answer

- **WHEN** no such helper runs, or it answers slowly
- **THEN** the page still shows every share without waiting for it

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

### Requirement: A dataset and its share in one form

Zino SHALL create a filesystem, its permissions and its share after one review and SHALL stop at the first failure.

#### Scenario: The share fails

- **WHEN** the server refuses the new share
- **THEN** the result names the filesystem and the permissions as done and the share as failed

#### Scenario: The new filesystem differs from the review

- **WHEN** a plan made after the creation differs in more than the GUID
- **THEN** that step and those after it do not run, and the result names them

#### Scenario: Other changes wait in the draft

- **WHEN** the draft holds changes to other shares
- **THEN** Zino refuses to create a filesystem with a share and changes neither
