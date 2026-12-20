# Dataset lifecycle design

**Proposed for review.** Reuse the [dataset change design](../archive/2026-12-20-add-dataset-changes/design.md): plain forms, fresh unprivileged previews, single-use session plans for two minutes, re-reading in `serve` and independent checks in the helper. Every target lies inside the [explicit grant](../../../docs/decisions/0023-dataset-write-scope.md). This change adds destructive steps, file access and secrets.

## Probe the native contract first

Run a disposable Debian guest before changing the helper ([ADR 0004](../../../docs/decisions/0004-privilege-separation.md)). Check as `alice` and as root:

- `zfs get -jp origin,clones,usedbysnapshots,encryptionroot,keystatus,keylocation,keyformat` and `zfs holds -H`: which readings work unprivileged and in what shape.
- `zfs destroy -nvp` for a dataset with snapshots and for `-r` on a snapshot name: whether a dry run needs privileges and whether its list is stable enough to bind a plan.
- `zfs diff -H` between snapshots and against the live dataset, including renames, names with spaces and newlines, and output size on a large tree.
- `zfs rollback` with and without `-r`, a busy mount and newer snapshots with clones or holds.
- `zfs create`, `load-key` and `change-key` with a passphrase on standard input: exit codes, prompts, minimum length, and whether the passphrase can appear in `zpool history`, the journal or `ps`.
- Copying a file from `.zfs/snapshot` with `openat2`: snapshot automount, symlinks in the path, a different filesystem mounted below, hard links and sparse files.

Record what differs from this design before writing the helper contract.

## Operations

| Operation                   | Native command                                                                                           | Confirmation                                  | Blocks                                                                      |
| --------------------------- | -------------------------------------------------------------------------------------------------------- | --------------------------------------------- | --------------------------------------------------------------------------- |
| Create filesystem           | `zfs create [-o p=v]... -- name`                                                                         | Review                                        | Name taken, parent missing or a volume, locked parent                       |
| Create volume               | `zfs create -V size [-b blocksize] [-o p=v]... -- name`                                                  | Review                                        | As above; size not a multiple of the block size                             |
| Create encrypted filesystem | `zfs create -o encryption=on -o keyformat=passphrase -o keylocation=prompt -- name`, passphrase on stdin | Review; passphrase at Apply                   | Encrypted parent with another root is fine; `feature@encryption` disabled   |
| Destroy dataset             | `zfs destroy -r -- name` for a dataset without child datasets                                            | Type the full name                            | Grant root, child datasets, dependent clones, holds                         |
| Destroy snapshots           | `zfs destroy [-r] -- name@snap`                                                                          | Type the full snapshot name                   | Holds, dependent clones; a changed `-nvp` list                              |
| Clone                       | `zfs clone [-o p=v]... -- snap target`                                                                   | Review                                        | Target taken or outside the grant                                           |
| Roll back                   | `zfs rollback [-r] -- name@snap`                                                                         | Type the full snapshot name                   | Grant root; newer snapshots with clones or holds; `-R` is never used        |
| Compare                     | `zfs diff -H -- snap [snap or dataset]`                                                                  | None; read through the helper                 | Snapshots of different datasets                                             |
| Restore file                | Helper copy, no native command                                                                           | Review                                        | Not a regular file, target name taken, too large, symlink or mount crossing |
| Load or unload key          | `zfs load-key -- name`, `zfs unmount` then `zfs unload-key -- name`                                      | Passphrase at Apply; review for unload        | Not an encryption root, busy                                                |
| Change key                  | `zfs change-key -o keyformat=passphrase -o keylocation=prompt -- name`                                   | Old key loaded; new passphrase twice at Apply | Not an encryption root                                                      |
| Reset overrides             | `zfs inherit -r -- property name`                                                                        | Review                                        | Quota and reservation; received or temporary sources                        |

Destroy and roll back are irreversible. The preview lists what is lost: the dataset's snapshots, newer snapshots, data written since the snapshot. For destroys show the native dry-run estimate if the probe confirms it, labelled as an estimate. A recursive `inherit` may affect a descendant created after review; that descendant already inherits, so the outcome is the same. A recursive snapshot destroy binds the plan to the dry-run list and refuses if it changes.

## Presets

Presets are versioned data in the binary, not configuration. Each proposes explicit values the operator can remove before review; none copies an inherited value. First set, open to review: **General** (no values), **Media** (`recordsize=1M`, `atime=off`), **Documents** (no values), **Backups** (`compression=zstd`), **VM volume** (volume, `volblocksize=16K`). Show the preset name and version in the preview, not in native properties. Standard view shows presets; Advanced shows every allowlisted property with its inherited value.

## Confirmation

The operator types the full target name. `serve` compares it byte for byte with the plan and stores the confirmation with it; a stale plan needs a new review and new typing. The helper still checks everything again; it cannot verify that a person typed, so the confirmation is a `serve` boundary.

## Files and secrets

Follow [ADR 0025](../../../docs/decisions/0025-file-access-in-snapshots.md) and [ADR 0026](../../../docs/decisions/0026-encryption-key-input.md). File restore names a snapshot, a path relative to the dataset root and a target name in the same directory. The helper opens the dataset's mountpoint, then the snapshot directory below `.zfs/snapshot`, resolving each step without symlinks or mount crossings. It compares the copy with the source by content after closing it. Secrets never enter a plan; the Apply form carries them once and `serve` forgets them after the request.

## Open questions

- Is `RESOLVE_NO_XDEV` compatible with `.zfs/snapshot` automounts, or must the helper open the snapshot as a separate mount and check its identity instead?
- Should destroy accept descendants with an explicit list in a later change, or stay limited to leaves?
- Size limit for restore and diff output, and whether diff paging is needed in 0.3.
