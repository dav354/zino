# Manage accounts, groups and file permissions

**Status: approved.**

## Why

A share says who may connect, the filesystem says who may read and write. Today Zino changes only owner, group and mode of the top directory. Two people who both may write need a group made in a terminal, and one group with write and another with read access is impossible. See the [measurements](design.md#measured).

## What Changes

- Show who can use a filesystem: the owner, the group and every entry of its POSIX ACL, by name and number.
- Give accounts and groups read or write access to a filesystem. New files inherit it. Existing files change only on request.
- Show accounts and groups of the host with their members. Create an account without a login shell and password, create a group and change its members.

Not in this change: deleting accounts and groups, Linux passwords and login shells, NFSv4 ACLs, permissions of a single file or subdirectory, a file browser, quotas per account, LDAP and domain accounts.

## Capabilities

### New Capabilities

- `file-access`: [Permissions, accounts and groups](specs/file-access/spec.md).

### Modified Capabilities

- `write-helper`: [Grant for accounts](specs/write-helper/spec.md).

## Impact

One new helper option, new typed requests and one new page. No new package and no new Rust dependency. See the [design](design.md), the [tasks](tasks.md) and [ADR 0047](../../../docs/decisions/0047-accounts-and-acls.md).
