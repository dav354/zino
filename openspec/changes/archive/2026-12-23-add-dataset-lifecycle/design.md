# Dataset lifecycle design

**Reviewed, probed and approved for implementation.** Reuse the [dataset change design](../2026-12-20-add-dataset-changes/design.md): plain forms, fresh unprivileged previews, single-use session plans for two minutes, re-reading in `serve` and independent checks in the helper. Every target lies inside the [explicit grant](../../../../docs/decisions/0023-dataset-write-scope.md). This change adds destructive steps, file access and secrets.

## Native contract

The [Debian probe](../../../../tests/vm/README.md#dataset-lifecycle) settled the readings and native behavior:

- `serve` reads origins, clones and holds and runs `zfs destroy -nvp` without privileges. `zfs holds` has no JSON output; parse its `-H` lines. A dry run does not see holds, so a destroy preview also needs the hold reading.
- `zfs diff` and files below `.zfs/snapshot` need root, so comparison and restore go through the helper. Decode the octal escapes of `zfs diff -H` and strip the mountpoint before showing names.
- Rollback does not fail on a busy filesystem; the preview warns that open files see the old contents. A clone of a newer snapshot blocks it.
- Passphrases work on a non-terminal standard input without confirmation. At Apply, the form asks twice when setting a new passphrase, and `serve` compares. Require 8 to 512 bytes without control characters before dispatch.
- `RESOLVE_NO_XDEV` cannot reach a snapshot: it is a separate mount. The helper opens `.zfs/snapshot/NAME` with `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS` from the dataset's mountpoint, checks that the result is a ZFS mount on a different device, then resolves the file below it with all three flags.

## Operations

| Operation                   | Native command                                                                                           | Confirmation                                                     | Blocks                                                                                                                       |
| --------------------------- | -------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| Create filesystem           | `zfs create [-o p=v]... -- name`                                                                         | Review                                                           | Name taken, parent missing or a volume, locked parent                                                                        |
| Create volume               | `zfs create -V size [-b blocksize] [-o p=v]... -- name`                                                  | Review                                                           | As above; size not a multiple of the block size                                                                              |
| Create encrypted filesystem | `zfs create -o encryption=on -o keyformat=passphrase -o keylocation=prompt -- name`, passphrase on stdin | Review; passphrase at Apply                                      | Encrypted parent with another root is fine; `feature@encryption` disabled                                                    |
| Destroy dataset             | `zfs destroy -r -- name` for a dataset without child datasets                                            | Type the full name                                               | Grant root, child datasets, dependent clones, holds                                                                          |
| Destroy snapshots           | `zfs destroy [-r] -- name@snap`                                                                          | Type the full snapshot name                                      | Holds, dependent clones; a changed `-nvp` list                                                                               |
| Clone                       | `zfs clone [-o p=v]... -- snap target`                                                                   | Review                                                           | Target taken or outside the grant                                                                                            |
| Roll back                   | `zfs rollback [-r] -- name@snap`                                                                         | Type the full snapshot name                                      | Grant root; newer snapshots with clones or holds; `-R` is never used                                                         |
| Compare                     | `zfs diff -H -- snap [snap or dataset]`                                                                  | None; read through the helper                                    | Snapshots of different datasets                                                                                              |
| Restore file                | Helper copy, no native command                                                                           | Review                                                           | Not a regular file, target name taken, too large, symlink or mount crossing                                                  |
| Load or unload key          | `zfs load-key` then `zfs mount` where allowed; `zfs unmount` then `zfs unload-key`                       | Passphrase at Apply or existing file for load; review for unload | Not an encryption root, busy or out-of-grant key users ([ADR 0026](../../../../docs/decisions/0026-encryption-key-input.md)) |
| Change key                  | `zfs change-key -o keyformat=passphrase -o keylocation=prompt -- name`                                   | Old key loaded; new passphrase twice at Apply                    | Not an encryption root                                                                                                       |
| Reset overrides             | `zfs inherit -r -- property name`                                                                        | Review                                                           | Quota and reservation; received or temporary sources                                                                         |

Destroy and roll back are irreversible. The preview lists what is lost: the dataset's snapshots, newer snapshots, data written since the snapshot. For destroys show the native dry-run list and estimate, labelled as an estimate. A recursive `inherit` may affect a descendant created after review; that descendant already inherits, so the outcome is the same. A recursive snapshot destroy binds the plan to the dry-run list and refuses if it changes. OpenZFS does not report a reclaim estimate for a dataset dry run. The helper also checks a clone's origin: the native dry run does not show automatic removal of an origin marked for deferred destruction. Fresh checks do not exclude concurrent native writes after the final check; see [ADR 0023](../../../../docs/decisions/0023-dataset-write-scope.md).

## Presets

Presets are versioned data in the binary, not configuration. Each proposes explicit values the operator can remove before review; none copies an inherited value. First set, open to review: **General** (no values), **Media** (`recordsize=1M`, `atime=off`), **Documents** (no values), **Backups** (`compression=zstd`), **VM volume** (volume, `volblocksize=16K`). Show the preset name and version in the preview, not in native properties. Standard view shows presets; Advanced shows every allowlisted property with its inherited value.

## Confirmation

The operator types the full target name. `serve` compares it byte for byte with the plan and stores the confirmation with it; a stale plan needs a new review and new typing. The helper still checks everything again; it cannot verify that a person typed, so the confirmation is a `serve` boundary.

## Files and secrets

Follow [ADR 0025](../../../../docs/decisions/0025-file-access-in-snapshots.md) and [ADR 0026](../../../../docs/decisions/0026-encryption-key-input.md). File restore names a snapshot, a path relative to the dataset root and a target name in the same directory. The helper opens the dataset's mountpoint, then the snapshot directory below `.zfs/snapshot`, resolving each step without symlinks or mount crossings. It writes to an unnamed inode, closes the writer, compares the synced copy with the source, then publishes without overwriting as described in ADR 0025. Reject files with setuid or setgid bits rather than restoring privileged executables under a new name. Restore Apply has its own 120-second client limit. Stop staging before that deadline and do not publish on an expired operation or known disconnect. Slow storage can still exceed the budget; an unnamed file left by a failed stage is never published. Secrets never enter a plan; the Apply form carries them once and `serve` forgets them after the request.

The comparison accepts a single reply capped at 256 KiB including JSON encoding and the newline. Stop adding entries at the byte or entry limit while still counting the complete native reading. If the native reading exceeds its 4 MiB limit, fail instead of guessing the total. Comparison work has a 30-second helper deadline within the existing 40-second client limit. A live `zfs diff` uses an OpenZFS temporary snapshot, cleaned up when the command ends.

## Decisions from review

- Destroy stays limited to datasets without child datasets in 0.3. Remove a subtree leaf by leaf.
- [Protect replication bookmarks](specs/dataset-lifecycle/spec.md#requirement-protect-replication-bookmarks) separately from snapshots. A bookmark can survive its snapshot. [OpenZFS rollback](https://openzfs.github.io/openzfs-docs/man/v2.3/8/zfs-rollback.8.html) with `-r` removes newer bookmarks. Compare creation transaction groups, not wall-clock seconds.
- Restore copies at most 1 GiB and only if the copy fits the dataset's available space. A comparison shows at most 1000 entries and the total count when it is longer; no paging.
- Encryption supports passphrases and existing key files, as in [ADR 0026](../../../../docs/decisions/0026-encryption-key-input.md).
- The five presets above stay as drafted, open to adjustment after the probe.
