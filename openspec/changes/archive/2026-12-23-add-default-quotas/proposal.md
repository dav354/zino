# Set default quotas for users and groups

**Status: implemented for [0.4](../../../../ROADMAP.md#04--interface-and-native-file-sharing), merged and archived.** See the [evidence](evidence.md). Follows the [rebuilt interface](../2026-12-23-rebuild-interface/proposal.md).

## Why

On a shared filesystem one user can fill the pool. Until OpenZFS 2.4 a limit had to be set for every user by name, and new users had none.

## What Changes

- Show and change `defaultuserquota` and `defaultgroupquota` on filesystems, where OpenZFS has them.
- Let the helper set both within the dataset grant ([ADR 0040](../../../../docs/decisions/0040-default-quotas-in-the-dataset-grant.md)).
- Not in this change: quotas for single users, limits on the number of files, project quotas and the use per user.

## Capabilities

### Modified Capabilities

- `dataset-changes`: [Default quotas](specs/dataset-changes/spec.md).

## Impact

One more fixed query on the dataset page and in property reviews. It fails on older releases, and only that failure means "not available". See the [tasks](tasks.md).
