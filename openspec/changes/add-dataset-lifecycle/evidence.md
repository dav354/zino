# Dataset lifecycle evidence

## Scope so far

2.1: dependencies on the dataset page. 2.2: one plan store and typed confirmation. 2.3: creation and recursive resets. The [native probe](../../../tests/vm/README.md#dataset-lifecycle-for-03) now checks the exact dependency query as `alice` and root (`marked-deps`). Both saw the same dataset and snapshot. The inventory page with active holds and clones and no helper still needs browser acceptance in 2.8.

## zfs-inventory

| Scenario                        | Evidence so far                                                                                                                                                                                                                                                                                                                             |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Clone and hold created over SSH | Fixture only: `clones_holds_and_snapshot_space_appear_without_a_helper` in [dependencies.rs](../../../crates/zfsui/tests/datasets/dependencies.rs) shows the hold count and clone per snapshot, snapshot space and the clone's origin, built from records the probe captured. The destructive router test shows both blockers for rollback. |
| Unreadable dependency           | Fixture only: `unreadable_or_foreign_dependencies_are_unknown_not_absent` covers a denied reading, a replaced dataset and a reading without the selection; holds then show as unknown. The destructive router test refuses an inconsistent native dry run.                                                                                  |

## explorer-access

| Scenario                      | Evidence so far                                                                                                                                                                                                                                          |
| ----------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Wrong or missing confirmation | Unit: rejects missing, shortened, padded or differently cased names and consumes the plan. [Router fixtures](../../../crates/zfsui/tests/datasets/destructive.rs): a mismatch executes nothing, issues a new plan and makes replay of the original fail. |
| Stale destructive plan        | Router fixtures: the helper refuses a changed recursive snapshot set even when only the helper sees it and its own native dry run agrees.                                                                                                                |

`plans_are_single_use_session_bound_and_expire` covers the store now shared by maintenance and dataset plans; the existing router tests for both still pass unchanged.

## dataset-lifecycle

| Scenario                 | Evidence so far                                                                                                                                                                                                                                                                                                                                                                                    |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Filesystem from a preset | [Playwright](../../../tests/e2e/explorer.spec.js) without JavaScript: Media creates `films` with local `atime=off`, local `recordsize=1048576` and inherited compression. [Router fixtures](../../../crates/zfsui/tests/datasets/create.rs): clearing overrides and a source-only change. [Helper fixtures](../../../crates/zfsui/tests/helper/create.rs): missing local values fail verification. |
| Volume                   | Playwright with JavaScript: root confirms `volsize=16777216` and `volblocksize=16384` for `vm-disk`. An 8 GiB request fails without leaving a volume. Router fixtures only: mismatched block size or GUID.                                                                                                                                                                                         |
| Invalid or occupied name | Playwright: a second `films` preview offers no Apply. Router and helper fixtures only: option prefix, nested name, missing grant, replaced or locked parent, invalid size and unsupported property.                                                                                                                                                                                                |
| Reset a branch           | Playwright without JavaScript: one `inherit -r` restores `atime=on` from `tank` on `photos` and `films`. [Router fixtures](../../../crates/zfsui/tests/datasets/property.rs): preview both children's compression overrides and refuse a changed source. [Helper fixtures](../../../crates/zfsui/tests/helper/reset.rs): no success if a descendant still reports a local value.                   |

### 2.4 — clone, destroy and rollback

The [Playwright lifecycle flow](../../../tests/e2e/destructive.js) runs without JavaScript and checks native state as root after each change. The [native probes](../../../tests/fixtures/lifecycle.jq) test OpenZFS independently: dry runs omit bookmarks and deferred clone origins; `rollback -r` removed the newer bookmark even after its snapshot was gone.

| Scenario                                          | Evidence so far                                                                                                                                                                                                                                                                                                                            |
| ------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Clone                                             | Playwright: the browser and root both reported `tank/media@browser` as the origin of `tank/media/check`. The report confirms only the expected `livelist` activation. [Router and helper fixtures](../../../crates/zfsui/tests/datasets/clone.rs) check failed origin verification, a changed source GUID and an out-of-grant destination. |
| Leaf dataset with snapshots                       | Playwright: both snapshots appear in the preview, a wrong name gets a fresh review, and root confirms the leaf and both snapshots are gone after one destroy.                                                                                                                                                                              |
| Blocked destroy and newer snapshots               | Playwright: refuse the clone's origin and rollback past a held snapshot. An attempted destroy of a busy mount fails and the dataset remains. [Router fixtures](../../../crates/zfsui/tests/datasets/destructive.rs) also cover the grant root, child datasets and a native dry run that disagrees.                                         |
| Recursive snapshot destroy                        | Playwright: a descendant snapshot added after review invalidates Apply; both snapshots remain. A new review lists both, and one recursive destroy removes them.                                                                                                                                                                            |
| Roll back to the latest snapshot                  | Playwright: plain rollback restores `latest` in the test file. Rolling back with `-r` later restores `before` and removes the newer snapshot. The preview warns that later writes are lost.                                                                                                                                                |
| Bookmarks at risk and bookmark added after review | Playwright: a leaf with a bookmark has no destroy plan; a bookmark added after rollback review stops Apply. Router and helper fixtures also cover a detached bookmark and a failed root-side reading.                                                                                                                                      |
| Deferred clone origin                             | Playwright: no destroy plan for the last clone of a deferred origin. The native probe confirms the unguarded OpenZFS command removes both.                                                                                                                                                                                                 |

[Socket tests](../../../crates/zfsui/tests/helper/reply.rs) cover contradictory, incomplete and oversized replies, a silent peer and a disconnected client. These cases use local sockets without ZFS.

### 2.5 — snapshot comparison and file restore

- **Compare:** [Router fixtures](../../../crates/zfsui/tests/datasets/compare.rs) parse the Debian diff, including renames and escaped names, check both result limits and refuse foreign or malformed native output. The same fixtures check mount and snapshot scope and confirm that no write request runs. In the Debian browser run without JavaScript, the comparison identified all four change kinds between snapshots and a later change against the live filesystem. Root saw no persistent temporary snapshot after the live comparison, and the report contained exactly two successful comparison logs and no unexpected writes.

## Checks

- Snapshot comparison: 246 Rust tests and all 21 Debian Playwright tests passed, including the guest report check.

- 2.4: all 21 Playwright tests and the guest report check passed. The report confirms the reviewed commands in pool history, clean process exits, no unexpected storage changes or changed watched files, no outgoing connections and no logged guest password. The new destroy and rollback flow is tested without JavaScript; broader coverage remains in 2.8.
- 2.4: `just check` passed 242 Rust tests and all 15 OpenSpec items. Nix omitted aarch64 Linux. The native lifecycle report passed all 78 probes.
- 2.3: all 21 Playwright tests passed in the Debian guest after scoping the preview selector to `ul[data-state]`. The [report check](../../../tests/vm/capture.sh) initially expected `auto` rather than the observed `18M` local refreservation for this 16 MiB volume. The native lifecycle check assumed a fixed sibling order. Both corrected checks passed on the original reports without rerunning the guests. No unexpected writes, changed files, outgoing connections or logged password were reported.
- 2.3: `just check` passed 232 Rust tests and all 15 OpenSpec items on x86_64 Linux. Nix omitted aarch64 Linux.

- After 2.2, `just check`: 221 Rust tests and all 15 OpenSpec items passed.
- After 2.1, `just fmt`, `just check` and `git diff --check`: 219 Rust tests and all 15 OpenSpec items passed. Nix omitted aarch64 Linux.
