## ADDED Requirements

### Requirement: File access inside the dataset grant

The helper SHALL read changed names and copy single files only below the mountpoint of a granted, mounted filesystem, resolving each path without symlinks or mount crossings, and SHALL never replace an existing entry. A restore SHALL publish the target name only after the copy and metadata have been verified.

#### Scenario: Path escapes

- **WHEN** a request names `..`, an absolute path, a symlink in any component or a path through another mounted filesystem
- **THEN** the helper refuses without opening the target

#### Scenario: Race with the target

- **WHEN** the target name is created between preview and apply
- **THEN** the copy fails without changing the existing entry

### Requirement: Secret input

The helper SHALL accept an encryption passphrase only in the request that uses it, pass it to the native command on standard input and keep it out of logs, responses, process arguments and history.

#### Scenario: Passphrase handling

- **WHEN** an encrypted filesystem is created or a key is loaded or changed
- **THEN** the passphrase appears in no log, response, plan, process argument list or pool history entry
