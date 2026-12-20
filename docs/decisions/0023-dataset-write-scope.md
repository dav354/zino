# 0023. Require an explicit dataset subtree for writes

**Status:** Accepted

## Context

[ADR 0022](0022-foreground-helper.md) authenticates a Unix account, not a particular web process. The [documented sudoers rule](../CLI.md#control-scrubs-and-trim) lets that account start a helper for pool maintenance. Adding dataset operations to that command would silently let existing callers retain blocks with snapshots, restrict writes with quotas or reserve pool capacity. A browser restriction alone would not protect the socket.

## Decision

Keep `sudo zfsui helper` limited to its current scrub and TRIM commands. Use `sudo zfsui helper --datasets tank/media` to add the reviewed dataset operations for one existing filesystem or volume and its descendants. This does not narrow or extend the pool maintenance grant. `--read-only` remains a separate mode with no writes.

Use a literal dataset argument in a narrow sudoers rule, not a wildcard. At startup resolve the full name, pool GUID and dataset GUID from native state and display the grant. Reject a missing or ambiguous root. Before each dataset write check all three again and enforce the subtree on every target, even on requests that bypass `serve`. A rename or replacement does not transfer an active grant. A new helper invocation resolves the name again.

## Alternatives

- Extending the default command would change what an existing sudoers entry authorizes during an upgrade.
- A flag without a dataset would make every imported pool writable through one grant.
- `zfs allow` would change persistent native permissions, outside the foreground deployment's ownership boundary.

## Consequences

The operator must restart the helper to choose a different subtree. A pool root names its whole dataset tree. Descendants created under the grant are eligible for new plans, never retroactively added to an approved plan. The grant limits write targets, not space accounting: reservations and snapshots can still affect other users of the pool. Any process under the invoking UID can use the enabled operations. External edits can still race a name-based native command after the final check.

The [native probe](../../tests/vm/README.md#dataset-writes-for-03) confirmed the unprivileged reads and literal sudo argument matching. The [guest run](../../openspec/changes/archive/2026-12-20-add-dataset-changes/evidence.md) confirmed the grant, a refused sibling, a replaced root and exactly the reviewed commands in pool history. The refused startup and a restart with less access are fixture tests.
