# Explain access

**Status: approved on 2026-12-30.**

## Why

"Why can Peter not write?" is the most common question about a NAS. The answer is spread over the share, the SMB password, the groups, the ACL with its mask, the directories above and `readonly` of the dataset. Zino already reads most of it, but on different pages, and compares it only when a share is changed.

## What Changes

**Check access** on the **Sharing** tab asks for an account and, if wanted, a path below the dataset. It answers for each way in, SMB, NFS and on the host itself:

> **Peter can read but not write over SMB.**
> The mask of the ACL on `/tank/photos` limits the group `family` to reading.

- **The first thing that blocks** comes as a sentence with a link to the page that changes it. All other checks stand below it, each with its result.
- **Three results:** allowed, blocked and unknown. Something that Zino cannot read or does not understand is unknown and named, and then no answer says "allowed".
- **NFS:** the server trusts the number that the client sends. The answer therefore holds for the number of the account on this host, for each entry of the export, and says so.

The check changes nothing and offers no repair of its own. It uses the rules that already [warn about a share](../improve-daily-use/specs/network-shares/spec.md).

## Decision

Zino computes the answer from what `serve` may read. The alternative is to let the helper ask the kernel in a thread with the identity of Peter. That is exact and also sees directories closed to `serve`, but it would tell a taken-over `serve` for every account which files exist. Zino therefore does without it: a directory that `serve` cannot enter gives "unknown". The guest compares the computed answers with those of the kernel.

Not in this change: a table of all people and all shares, files on the client, Kerberos, SELinux and AppArmor, and access while a program holds a lock.

## Capabilities

### Modified Capabilities

- `file-access`: [Check the access of an account](specs/file-access/spec.md).

## Impact

A page that only reads, open to viewers, who can already see shares, accounts and permissions. No helper operation, grant or dependency. See the [tasks](tasks.md).
