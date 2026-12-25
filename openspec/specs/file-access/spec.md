# file-access Specification

## Purpose

Who may use the files of a filesystem, and the accounts and groups of the host behind that. [ADR 0047](../../../docs/decisions/0047-accounts-and-acls.md) has the grant and the reasons, the [guest lab](../../../tests/vm/README.md#permissions-and-accounts) what was measured.

## Requirements

### Requirement: Effective permissions

Zino SHALL show the owner, the group and every ACL entry of the top directory of a mounted filesystem with what each may effectively do.

#### Scenario: Limited by the mask

- **WHEN** an entry allows writing but the mask does not
- **THEN** the page shows read access and says that the mask limits it

#### Scenario: Unknown number

- **WHEN** an entry names a number without an account
- **THEN** the page shows the number, and a change of other entries keeps it

### Requirement: Access for several accounts

Zino SHALL give accounts and groups read or write access to a filesystem so that new files inherit it.

#### Scenario: Two writers

- **WHEN** Anna and Ben may write and Anna creates a file
- **THEN** Ben can change it, locally and over SMB

#### Scenario: ACLs are off

- **WHEN** the filesystem has `acltype=off`
- **THEN** the review lists the property change and every child that inherits it

#### Scenario: Changed meanwhile

- **WHEN** the permissions change after the review
- **THEN** nothing is changed and a new review appears

### Requirement: Existing files only on request

Zino SHALL leave existing files unchanged unless the operator asks for them. The form SHALL then offer a snapshot first, because the former permissions are recorded nowhere else.

#### Scenario: Stay in the filesystem

- **WHEN** the change includes existing files and the filesystem contains links and a mounted child
- **THEN** the targets of the links and the files of the child stay unchanged

#### Scenario: Stopped job

- **WHEN** the operator stops the job
- **THEN** the task says how many files have changed and that the others have not

### Requirement: Accounts and groups

Zino SHALL create accounts that cannot sign in to Linux, create groups, and change the members of groups outside the system range.

#### Scenario: System group

- **WHEN** a request adds an account to a group below GID 1000
- **THEN** the helper refuses it, also from a client that bypasses `serve`

#### Scenario: Name that means root

- **WHEN** a request creates or fills a group that common software trusts like root, such as `admin` or `docker`
- **THEN** the helper refuses it, whatever number the group has

#### Scenario: Name in use

- **WHEN** `getent` lists the name, whatever account source it comes from
- **THEN** the form refuses it
- **AND** a name in a source that is not listed is refused by the native command, and nothing changes
