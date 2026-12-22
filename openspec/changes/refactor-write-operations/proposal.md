# Rebuild the write path before pool management

**Status: approved for [0.3](../../../ROADMAP.md#03--controlled-zfs-writes), before the remaining acceptance tasks of the [dataset lifecycle](../add-dataset-lifecycle/tasks.md) and before [pool management](../add-pool-management/proposal.md).**

## Why

A review of the whole project found that each new write operation touches about eight files and repeats its security checks in a different place. Snapshots, for example, skipped the pool writability check that every other dataset write runs. Native writes were killed after ten seconds, the helper answered one connection at a time, and the browser's write path lived inside HTML handlers. Tests asserted on English prose, and the most security-sensitive file code was covered only by the Debian guest run. Pool management will roughly double the number of operations and is the most dangerous area, so these costs grow with every change that follows.

## What Changes

- Decide and implement four cross-cutting rules: `libc` for system calls ([ADR 0027](../../../docs/decisions/0027-libc-for-system-calls.md)), an internal helper protocol with typed responses ([ADR 0028](../../../docs/decisions/0028-internal-helper-protocol.md)), a grant set ([ADR 0029](../../../docs/decisions/0029-helper-grant-set.md)), and native writes that run to completion one at a time ([ADR 0030](../../../docs/decisions/0030-native-writes-run-to-completion.md)).
- Give each helper operation one module that declares the resources it touches and the pool capabilities it needs; one dispatcher checks grant, subtree and pool for every operation.
- Move review and apply out of the HTML handlers into a plan service with typed results. The handlers render them through one message table and a stable `data-reason` marker.
- Fix review findings: restore only where the requesting account could write ([ADR 0025](../../../docs/decisions/0025-file-access-in-snapshots.md)), refuse key changes for key files ([ADR 0026](../../../docs/decisions/0026-encryption-key-input.md)), wipe passphrases after use, refuse concurrent sign-in checks, use `current-password` for loading a key and quote apostrophes in displayed commands.
- Improve the tests: local tests of the restore path, property tests for validators and parsers, mutation testing, markers instead of prose, and named cases instead of long scripts. Add `just cov` and `just mutants`.
- Not in this change: new storage operations, a JSON write API, CLI apply, more than one `--datasets` flag and any change to the technology table.

## Capabilities

### Modified Capabilities

- `write-helper`: [Writes run to completion, one at a time, and every dataset write checks its pool](specs/write-helper/spec.md).
- `explorer-access`: [One sign-in check at a time](specs/explorer-access/spec.md).
- `dataset-lifecycle`, still in its own change: [restore target permission and key files](../add-dataset-lifecycle/specs/dataset-lifecycle/spec.md).

## Impact

Helper protocol, helper dispatcher, `serve` write handlers and tests. Adds `libc` as a direct dependency (already in the lockfile) and `proptest` as a development dependency. The dev shell gains `cargo-mutants` and LLVM tools for `cargo llvm-cov`. See the [design](design.md) and [tasks](tasks.md).
