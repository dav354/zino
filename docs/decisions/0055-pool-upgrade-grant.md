# 0055. Upgrade a pool through a grant of its own

**Status:** Accepted; used by [Upgrade pools](../../openspec/changes/upgrade-pools/proposal.md)

## Context

`zpool upgrade` enables every feature that the installed OpenZFS supports. It cannot be undone, and an older system or a boot loader may no longer read the pool. The [grants for pools](0024-pool-and-disk-grants.md) are planned for 0.6, but operators ask for this one after every update of ZFS.

## Decision

- Add the helper option `--pool-upgrade POOL`, once for each pool. No other grant implies it. It stays bound to the GUID of the pool that the helper first finds under this name, like a [dataset grant](0023-dataset-write-scope.md); another pool with the name needs a restart of the helper.
- Zino runs only `zpool upgrade POOL`. The property `compatibility` limits it natively and stays as it is.
- The review names every feature that becomes enabled, those that become active at once, and the first OpenZFS release that knows all of them, as far as the compatibility files of the host tell. It needs the exact name of the pool.
- A pool that carries `/boot`, or whose property `bootfs` is set without a separate boot pool, gets the strongest warning. As everywhere, Zino warns and the operator decides.
- A pool that is not `ONLINE`, is read-only or has a checkpoint shows that in the review. A checkpoint is the only way back and is offered nowhere as a promise.
- A pool whose health is `SUSPENDED` is the exception that Zino refuses, because the command cannot succeed: OpenZFS 2.3.9, 2.4.1 and 2.4.4 ended it with "pool I/O is currently suspended" and changed nothing. The helper checks the health on the same reading as the identity, right before the command. The page names `zpool clear POOL`, which helps once the devices are back.

## Alternatives

- **Enable single features** with `zpool set feature@…`: more precise, but each needs an explanation and its dependencies. Later, if someone asks.
- **Wait for 0.6**: the grant there would cover import, export and new disks too.
- **Refuse boot pools**: protects from a real accident, but takes a decision that belongs to the operator.

## Consequences

The message of `zpool status` that suggests an upgrade gets a way to act on it. Zino never recommends the upgrade by itself: a pool without it is healthy, so it is not listed under what needs attention.
