## ADDED Requirements

### Requirement: Check the access of an account

For an account and a mounted filesystem, or a path below it, the explorer SHALL say separately for SMB, for NFS and for the host itself whether the account may read and write. It SHALL name the first thing that blocks, list every check with its result, and change nothing.

#### Scenario: Limited by the mask

- **WHEN** Peter's group may write to the share and has a writing ACL entry, but the mask allows only reading
- **THEN** the answer is that he can read and not write, and names the mask and the directory

#### Scenario: Read-only dataset

- **WHEN** share and permissions allow writing and the dataset has `readonly=on`
- **THEN** the answer names the property and the dataset it is inherited from

#### Scenario: No SMB password

- **WHEN** the account may use the share but has no SMB password or a disabled one
- **THEN** SMB is blocked for that reason, and the answer for the host itself is not affected

#### Scenario: Directory above

- **WHEN** a directory above the path may not be entered by the account
- **THEN** the answer names that directory, not the permissions of the target

#### Scenario: Nobody shares it

- **WHEN** no share covers the path
- **THEN** SMB and NFS say so, and only the host itself is checked further

### Requirement: Unknown is an answer

If a check cannot be read, or the configuration has something that Zino does not evaluate, the answer SHALL be unknown with that reason, unless something else blocks for certain. Zino SHALL NOT say that access is allowed while a check is unknown.

#### Scenario: Closed directory

- **WHEN** Zino itself cannot enter a directory on the way to the path
- **THEN** the answer is unknown, names the directory and gives a command to check on the host

#### Scenario: Option of Samba

- **WHEN** the share has an option that changes who may do what and that Zino does not evaluate, such as `force user`
- **THEN** the answer for SMB is unknown and names the option

#### Scenario: Blocked in any case

- **WHEN** one check is unknown and the dataset is not mounted
- **THEN** the answer is blocked, because the unknown check cannot change it

### Requirement: Access over NFS

For NFS the explorer SHALL answer for each host or network of the export, with the UID and groups of the account on this host. It SHALL say that the client decides which number it sends.

#### Scenario: Read-only for one network

- **WHEN** an export allows writing for one host and reading for a network
- **THEN** both have an answer of their own

#### Scenario: All squashed

- **WHEN** the export has `all_squash`
- **THEN** the answer is checked for the anonymous account and says so

### Requirement: Same answer as the kernel

For every combination that the guest tests, the computed answer SHALL match what the kernel and Samba allow, or be unknown.

#### Scenario: Comparison in the guest

- **WHEN** the guest tries to read and write as each account over each way
- **THEN** no answer says allowed where the attempt fails, or blocked where it succeeds
