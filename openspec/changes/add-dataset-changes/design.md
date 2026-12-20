# Dataset change design

**Proposed for review.** The [scope decision](../../../docs/decisions/0023-dataset-write-scope.md) and [scenarios](proposal.md#capabilities) define who can write and what the operator can do. Keep the existing unprivileged HTTP process and foreground helper. No configuration file, new service, direct browser access to the socket or persistent permission changes.

## Check the native contract first

Use a disposable Debian guest with nested filesystems, a zvol, a similarly named sibling, a second pool and local overrides. Compare `alice` and root with the same fixed queries. Check JSON shape, empty listings, numeric units, sources, locked datasets, feature support, `--` handling and how native failures appear. Test literal sudoers arguments, including refusal of a different subtree. Record the results before changing the helper, as [ADR 0004](../../../docs/decisions/0004-privilege-separation.md) requires.

Candidates in addition to the [existing readers](../../../crates/zfsui/src/host.rs): `zfs list -jp -t snapshot -o name,guid,creation` scoped to the selected dataset or its subtree, and `zfs get -jp -t filesystem,volume guid,compression,atime,recordsize,quota,reservation`. Keep snapshot reads on demand on dataset pages. A snapshot listing failure should not hide filesystem or volume details. No retry as root for display. Verify the actual JSON for snapshots before reusing a dataset decoder.

## From a form to a native command

1. Reuse plain POST forms, the origin and session checks and the [write path](../../../ARCHITECTURE.md#write-path). A read-only server and the demo never probe the helper. In writable mode ask the helper for its dataset scope on the selected dataset page. A missing, old or maintenance-only helper leaves reads available and offers no dataset Apply action.
2. Build the preview from fresh native state, not the shared display cache. Store a typed operation, the grant and the relevant preconditions in the existing two-minute, single-use session plan. The browser submits only the plan ID to apply. Never trust a client-supplied list of commands, descendants or flags.
3. Re-read in `serve` on apply. Under the helper's existing serialization, independently check the peer, mode, grant, writable pool, target type, name, GUIDs and operation-specific evidence. Recompute the operation from the root reading. Unknown, incomplete, stale or oversized evidence blocks the write. Volatile counters such as free bytes are not identity fields. Recheck space constraints rather than requiring identical free space.
4. Run one fixed `/usr/sbin/zfs` argument vector with the existing cleared child environment and limits. Read back the affected state, invalidate stale display data and report the observed result. Distinguish refusal before dispatch, native failure and an unverified outcome after dispatch. Never blindly retry or attempt rollback.

Use a separate versioned dataset request for scope discovery, snapshot creation, property set and property inherit. Preserve version 1 for maintenance. No fallback from an unsupported dataset request to a less restricted command. Validate the complete message and reject unknown fields. Keep messages bounded, including recursive plans: measure representative requests in the lab against the current 4096-byte request limit. Refuse an oversized plan at preview instead of silently truncating it or splitting it into writes.

## Snapshots

Accept a single snapshot component, not a dataset path or an option. Validate each complete native name and its length. Resolve the selected dataset from inventory and enumerate descendants by component, not string prefix. Check every proposed name for collisions. Bind the sorted names and dataset GUIDs to the reviewed plan. A new or missing child, changed identity or new collision invalidates the plan.

Prefer one `zfs snapshot -- tank/media@daily tank/media/photos@daily` over `-r` or a loop. The explicit list cannot pick up an unreviewed new child during the last race window and keeps the native operation atomic. Confirm this on the guest, including an existing child snapshot. Show that snapshots retain blocks as data changes; do not promise a fixed future cost. Read back names and creation times from ZFS, not the server clock.

## Properties

Proposed input subset for the guest probe, not a claim about every host:

| Property      | Targets            | Inputs                                     | Preview                                                                            |
| ------------- | ------------------ | ------------------------------------------ | ---------------------------------------------------------------------------------- |
| `compression` | Filesystem, volume | `off`, `on`, `lz4`, `zstd`, inherit        | New writes; existing blocks are not recompressed                                   |
| `atime`       | Filesystem         | `on`, `off`, inherit                       | Future reads can update access times; check temporary mount overrides              |
| `recordsize`  | Filesystem         | Powers of two from 512 B to 1 MiB, inherit | Newly created files, not a rewrite of existing files                               |
| `quota`       | Filesystem         | Positive byte count or `none`              | Hard limit including descendants and snapshots, subject to ancestor limits         |
| `reservation` | Filesystem, volume | Positive byte count or `none`              | Guaranteed space charged against ancestor capacity, distinct from `refreservation` |

Use checked integer conversion and canonical decimal bytes. Reject overflow, unsupported types and unverified prerequisites before preview. Check pool feature evidence for LZ4, Zstandard and large blocks, plus the host record size limit. Do not enable a feature or change a mount to make a plan work. Call out possible first use of an enabled feature. Verify `none` and the resulting native source rather than treating it as inheritance.

For one property at a time use `zfs set -- property=value dataset` or `zfs inherit -- property dataset`, never recursive set, `inherit -r` or `inherit -S`. Resolve the effective ancestor or native default before offering inherit on a local override. A parent outside the grant may supply a value but is never a write target. Compare the relevant source chain and affected descendant identities and values, including source-only changes. A local override shields its branch from inheritance. Do not guess through ambiguous received or temporary sources. Distinguish inherited settings from the space impact of a quota or reservation.

## Limits and verification

A final native name lookup can still race an external rename. Scope checks and postcondition reads narrow that risk but do not lock out SSH. The guest must also test changed scope after helper restart, replaced datasets, failures and no unrelated storage changes. Use fixtures for malformed or unrepresentable readings. Verify the browser with and without JavaScript. No snapshot deletion, rollback or mount management is authorized.

Native references for the probe: OpenZFS 2.3.9 [properties](https://github.com/openzfs/zfs/blob/zfs-2.3.9/man/man7/zfsprops.7), [set and inherit](https://github.com/openzfs/zfs/blob/zfs-2.3.9/man/man8/zfs-set.8) and [snapshot](https://github.com/openzfs/zfs/blob/zfs-2.3.9/man/man8/zfs-snapshot.8).
