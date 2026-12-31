# 0023. Require an explicit dataset subtree for writes

**Status:** Accepted

## Context

[ADR 0022](0022-foreground-helper.md) authenticates a Unix account, not a web process. Adding dataset operations to the plain `helper` command would silently let existing [sudoers rules](../CLI.md#control-scrubs-and-trim) retain blocks with snapshots, restrict writes with quotas or reserve pool space. A restriction in the browser would not protect the socket.

## Decision

`sudo zino helper` never changes datasets. `--datasets tank/media` adds the reviewed dataset operations for one existing filesystem or volume and its descendants. It neither narrows nor extends pool maintenance. `--read-only` stays a separate mode.

- **Literal argument.** The sudoers rule names the dataset, without a wildcard.
- **Bound to identity.** The helper resolves the full name, pool GUID and dataset GUID at startup and prints them. A root that is missing or cannot be read holds up nothing else: the helper names it and tries again whenever `serve` asks for its grants, so there is no loop of native commands. Until then the name from the command line counts, as at a start; the first dataset found is logged with its GUID and stays the only one. The helper checks all three again before each write and enforces the subtree on every target, also for requests that bypass `serve`. A rename or replacement does not transfer the grant.
- **Snapshots of a subtree** use one `zfs snapshot` with every reviewed name instead of `-r`. A child created meanwhile cannot slip in, and the command stays atomic.
- **`sync`** may be set and inherited as `standard`, `always` or `disabled`. A review that leads to `disabled` warns that confirmed writes can be lost in a crash. It needs no typed name, because the change is reversible and destroys nothing by itself.
- **Default quotas** (`defaultuserquota` and `defaultgroupquota`, OpenZFS 2.4) may be set on filesystems. They are never inherited and OpenZFS reports no source, so Zino treats any value other than 0 as set there.

## Alternatives

- Extending the default command would change what an existing sudoers entry allows.
- A flag without a dataset would make every imported pool writable.
- `zfs allow` changes persistent native permissions, outside the foreground deployment's ownership.
- A separate grant for `sync` protects little against a caller that may destroy datasets in the same subtree.
- Refusing to start without every root would also keep everybody out of an installed Zino when a pool fails, because the helper checks the passwords.
- Leaving out `sync=disabled` would send operators back to SSH for the value they ask for most.
- Rollback with `-R` would also destroy clones of newer snapshots. Zino never uses it, and a clone blocks the rollback instead.
- Tying the `sync` warning to ECC memory would mislead, because ECC does not protect against this loss.
- Quotas for single users first would need a list of accounts and their use, which belongs to the later work on users.
- Checking the version for default quotas instead of trying the query misses vendors that add them to older releases.

## Consequences

A grant whose dataset is replaced or gone blocks changes there and nowhere else. The operator restarts the helper to choose another subtree. A pool root names its whole tree. New descendants can enter new plans, never an approved one. The grant limits targets, not space: reservations and snapshots still affect other users of the pool, and a low default quota blocks every user at once. Any process under the invoking UID can use the grant. An external edit can still race a native command after the last check.

New operations let an existing `--datasets` rule allow more after an update. Before the first release this affects nobody; afterwards it needs a release note.

The [native probe](../../tests/vm/README.md#dataset-writes) and the [browser scenarios](../../tests/vm/README.md#browser-scenarios) confirmed unprivileged reads, literal sudo matching, a refused sibling, a replaced root and exactly the reviewed commands in pool history. A dataset that is missing at startup, a restart with less access and default quotas are fixture tests; the lab guest has OpenZFS 2.3.9.
