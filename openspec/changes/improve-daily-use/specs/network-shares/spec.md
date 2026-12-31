## ADDED Requirements

### Requirement: A share brings the permission it needs

The form of an SMB share SHALL propose to let the chosen accounts and groups into the top directory, as far as they lack the right. The form and the review SHALL show the change and its command, and the operator can leave it out. Existing files SHALL keep their permissions unless the operator starts the work for them. The change SHALL need the same grant as **Owner and permissions**.

#### Scenario: Write to a directory of root

- **WHEN** alex may write to a share whose directory belongs to root, and the operator applies the review
- **THEN** alex can create a file through the share, and the files that were there keep their mode

#### Scenario: Left out or not allowed

- **WHEN** the operator leaves the change out, or the grant does not cover it
- **THEN** the review, the result and the tab **Sharing** warn who cannot use the share and link to **Owner and permissions**

### Requirement: Address for clients

The list of shares and the result of a change SHALL name what a client opens: `\\host\share` and `smb://host/share`, or `host:/path` for NFS.

#### Scenario: A new share

- **WHEN** the operator has applied the share `photos`
- **THEN** the result names both forms of its address

### Requirement: One change leaves the draft

The review of the shares SHALL let the operator take out one change and keep the others. A change of a dataset that no longer exists SHALL leave the draft by itself, and the review SHALL say so. **Discard** SHALL ask first and name whose changes would be lost.

#### Scenario: Two changes

- **WHEN** the draft holds two changes and the operator takes one out
- **THEN** the review shows only the other one

#### Scenario: Destroyed dataset

- **WHEN** a dataset is destroyed while a change of its share waits
- **THEN** the other changes can still be reviewed and applied

#### Scenario: Draft of somebody else

- **WHEN** bob discards a draft that alice made
- **THEN** he is told so before anything is lost
