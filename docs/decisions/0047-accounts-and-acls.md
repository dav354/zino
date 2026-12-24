# 0047. Grant account changes explicitly and write ACLs without extra tools

**Status:** Accepted; used by the [permissions change](../../openspec/changes/manage-permissions/proposal.md)

## Context

[ADR 0033](0033-share-grants-and-smb-passwords.md) left Linux accounts to a separate operation. Access for more than one group needs POSIX ACLs. Both change who can reach data, and membership in some groups means root.

## Decision

- Add a separate `--accounts` grant for creating accounts and groups and changing members. Refuse everything below UID or GID 1000. Created accounts have no login shell and no password. Also refuse names such as `admin`, `docker` and `wheel` at any number: Ubuntu's sudoers file grants root to `admin` although the group does not exist, so whoever creates it would get root.
- Never delete accounts or groups.
- Put ACLs under `--shares`, within the dataset grant. Whoever may publish a filesystem on the network may already decide who reaches it. No release exists yet whose sudoers rules this would widen.
- Read and write ACLs through the kernel's extended attributes with `rustix`. Walk files in the helper, with descriptors relative to their directory and without following links.

## Alternatives

- A fourth option only for ACLs is stricter, but every share with two writers would need it.
- `setfacl` is an optional package on Debian, and its recursion walks into mounted children.
- A system group for Zino's accounts would be a second source of truth.

## Consequences

An operator with `--shares` can change access to every file of the granted filesystems. `--accounts` applies to the whole host. Existing files cannot be reset without a snapshot.
