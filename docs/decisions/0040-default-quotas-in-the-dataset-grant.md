# 0040. Let the dataset grant change default quotas

**Status:** Accepted

Extends the operations of [ADR 0023](0023-dataset-write-scope.md). The scope of the grant stays the same.

## Context

OpenZFS 2.4 adds a quota for every user or group without one of their own. The properties belong to one filesystem, are never inherited, and are reported without a source.

## Decision

`zfsui helper --datasets` may set `defaultuserquota` and `defaultgroupquota` on filesystems in its subtree. zfsui treats a value other than 0 as set there, because OpenZFS does not say.

## Alternatives

- Quotas for single users first: they need a list of accounts and their use, which belongs to the later work on users.
- Reading the version instead of trying the query: a vendor may add the properties to an older release.

## Consequences

A low default blocks writes of every user at once, so the review names who is affected. An existing sudoers entry for `--datasets` allows more after an update; there is no release yet.
